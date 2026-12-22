import { render, renderHook } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { ConnectionDto, ProjectSource } from '@constructor-studio/mfe-shared';
import { ARTIFACT_NODE_TYPES } from '@constructor-studio/mfe-shared/artifacts/types';

/** The Sources rows and the load the table calls (#685, DoD `...-sources-reads`). */

type Query = { data?: unknown; isLoading: boolean; isError: boolean; error?: unknown };
type Key = 'config' | 'nodes' | 'connections' | 'activity' | 'specs' | 'documents' | 'clones' | 'runs';

const { queries, asked, config, lines, studio, invalidate, triggerLoad } = vi.hoisted(() => ({
  queries: { current: {} as Record<string, Query> },
  asked: [] as unknown[],
  config: { current: { config: null as unknown, loading: false, unset: false, failed: false } },
  lines: { current: [] as unknown[] },
  studio: {
    current: { own: [] as { created_at: string }[], loading: false, failed: false },
  },
  invalidate: vi.fn(),
  triggerLoad: vi.fn(),
}));

const descriptor = (key: Key) => (params?: unknown) => ({ key, params });

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: {
    getService: () => ({
      getTenantMetadata: descriptor('config'),
      nodes: descriptor('nodes'),
      connections: descriptor('connections'),
      sourceActivity: descriptor('activity'),
      specsPerSource: descriptor('specs'),
      cloneStatus: descriptor('clones'),
      runs: descriptor('runs'),
    }),
  },
  // A key that is not one of the services' is the hook's own read with nothing to ask.
  useApiQuery: ({ key }: { key: Key | readonly unknown[] }) => {
    asked.push(key);
    if (typeof key !== 'string') return { data: null, isLoading: false, isError: false };
    // The sync runs are extra: a test that does not answer them reads none.
    return queries.current[key] ?? { data: { items: [], total: 0 }, isLoading: false, isError: false };
  },
  useQueryCache: () => ({ invalidate }),
}));
vi.mock('@gears-frontx/ui-kit', async (importOriginal) => ({
  ...await importOriginal<typeof import('@gears-frontx/ui-kit')>(),
  useDataGrid: () => ({ triggerLoad }),
}));
vi.mock('@constructor-studio/mfe-shared', () => ({
  AccountsApiService: class {},
  ConnectorsApiService: class {},
  StudioTasksApiService: class {},
  PROJECT_CONFIG_TYPE: 'project-config',
  projectConnectionsParams: (projectId: string) => ({ tenantId: projectId, withAncestors: true }),
  useProjectConfig: () => config.current,
  projectConfigQuery: (accounts: { getTenantMetadata: (params: unknown) => unknown }, tenantId: string) =>
    accounts.getTenantMetadata({ tenantId, metadataType: 'project-config' }),
  kitAbsent: (e: { notInstalled?: boolean } | undefined) =>
    e?.notInstalled ? { kit: null, reason: 'not_installed', detail: null } : null,
  responseStatus: (e: { status?: number } | undefined) => e?.status ?? null,
}));
vi.mock('@constructor-studio/mfe-shared/artifacts', () => ({ ArtifactIngestApiService: class {} }));
vi.mock('@constructor-studio/project-specs-shared/documents', () => ({ DocumentsApiService: class {} }));
vi.mock('@constructor-studio/mfe-shared/artifacts/sync', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared/artifacts/sync')>()),
  useProjectImport: () => ({ repos: lines.current }),
}));
vi.mock('@constructor-studio/project-specs-shared/documents/read', () => ({
  useProjectDocuments: (workspaceId: string | null) => {
    if (workspaceId) asked.push('documents');
    return { documents: studio.current.own, ...studio.current };
  },
}));
vi.mock('@constructor-studio/mfe-shared/artifacts/read', () => ({
  repositoryNodesParams: (scope: string) => ({ scope, type: 'repo', limit: 200 }),
}));

import { neverSynced, type SourceRow, type SourcesTableRow } from '../model/sourceRows';
import { sourceRowMenu } from '../model/sourceRowMenu';
import { SOURCES_FILTER_KEYS, useSourcesLoad, type SourcesLoad } from './useSourcesLoad';

const answered = (data: unknown): Query => ({ data, isLoading: false, isError: false });
const failedQuery: Query = { data: undefined, isLoading: false, isError: true };
const pending: Query = { data: undefined, isLoading: true, isError: false };

const source = (full_path: string, connection_id = 'c-github'): ProjectSource => ({
  connection_id,
  full_path,
  clone_url: `https://example.test/${full_path}.git`,
});

const connection = (id: string, provider: string) =>
  ({ id, provider, label: id, base_url: '', secret_ref: `studio-connection-${id}` }) as ConnectionDto;

const SOURCES = [source('acme/api'), source('acme/web'), source('lab/tool', 'c-bitbucket')];

function answerAll() {
  queries.current = {
    nodes: answered({
      nodes: [
        {
          type_id: ARTIFACT_NODE_TYPES.repo,
          instance_id: 'n-api',
          value: {
            full_path: 'acme/api',
            provider: 'github',
            connector_id: 'studio-connection-c-github',
            synced_at: '2026-10-14T10:52:00Z',
          },
        },
      ],
      total: 1,
    }),
    connections: answered({ items: [connection('c-github', 'github'), connection('c-bitbucket', 'bitbucket')] }),
    activity: answered({
      items: [{ repo: 'n-api', open: 2, merged: 1, commits: 5, days: [0, 0, 1, 0, 0, 1, 0] }],
      total: 1,
      days: 7,
    }),
    specs: answered({ items: [{ repo: 'n-api', specs: 12 }], total: 1, files_known: true }),
    clones: answered({
      items: [
        {
          clone_url: 'https://example.test/acme/api.git',
          full_path: 'acme/api',
          state: 'failed',
          at: '2026-11-12T09:30:00Z',
          by: 'ide_session',
          cause: 'connection_not_found',
          action: 'reconnect',
        },
        { clone_url: 'https://example.test/acme/web.git', full_path: 'acme/web', state: 'never' },
        {
          clone_url: 'https://example.test/lab/tool.git',
          full_path: 'lab/tool',
          state: 'cloned',
          at: '2026-11-12T09:00:00Z',
          by: 'desktop',
        },
      ],
      total: 3,
    }),
  };
  studio.current = { own: [], loading: false, failed: false };
}

const repositories = (rows: readonly SourcesTableRow[]) =>
  rows.filter((row): row is SourceRow => row.kind === 'repository');
const pathOf = (row: SourcesTableRow) => (row.kind === 'uploads' ? 'uploads' : row.fullPath);

/** The hook, and its bridge rendered as the grid would. */
function mount(workspaceId: string | null = 'ws-1') {
  let projectId = 'p-1';
  const hook = renderHook((props: { projectId: string }) => useSourcesLoad(props.projectId, workspaceId, 'Uploaded files', 'org-1'), {
    initialProps: { projectId },
  });
  const grid = render(hook.result.current.rowsBridge);
  return {
    get view(): SourcesLoad {
      return hook.result.current;
    },
    rerender(next = projectId) {
      projectId = next;
      hook.rerender({ projectId });
      grid.rerender(hook.result.current.rowsBridge);
    },
  };
}

/** The reads asked again, apart from the sync runs' listing. */
const rereads = () =>
  invalidate.mock.calls.map(([query]) => (query as { key: string }).key).filter((key) => key !== 'runs');

const importLine = (runId: string | null, status: string) => ({
  repo: 'acme/web',
  runId,
  status,
  reason: null,
  cancelling: false,
});

beforeEach(() => {
  answerAll();
  config.current = { config: { sources: SOURCES }, loading: false, unset: false, failed: false };
  lines.current = [];
  asked.length = 0;
  invalidate.mockReset();
  triggerLoad.mockReset();
});

describe('useSourcesLoad', () => {
  it('gives rows for a synced GitHub repository, an unsynced one and a Bitbucket one', () => {
    const { view } = mount();

    expect(view.ready).toBe(true);
    expect(view.failed).toBe(false);
    expect(
      repositories(view.rows).map((row) => [row.fullPath, row.lastSync, row.specs, row.activity?.open])
    ).toEqual([
      ['acme/api', { kind: 'synced', at: '2026-10-14T10:52:00Z' }, 12, 2],
      ['acme/web', { kind: 'not_synced' }, null, undefined],
      ['lab/tool', { kind: 'unavailable', provider: 'bitbucket' }, null, undefined],
    ]);
    expect(view.footer).toEqual({ sources: 3, specs: 12, openPullRequests: 2 });
    expect(view.windowDays).toBe(7);
  });

  it('reads whether each source could be cloned, and says nothing of it when that read fails (#1071)', () => {
    const sources = mount();
    expect(asked).toContainEqual('clones');
    expect(repositories(sources.view.rows).map((row) => [row.fullPath, row.clone.kind])).toEqual([
      ['acme/api', 'failed'],
      ['acme/web', 'never'],
      ['lab/tool', 'cloned'],
    ]);
    expect(repositories(sources.view.rows)[0].clone).toMatchObject({
      cause: 'connection_not_found',
      action: 'reconnect',
      by: 'ide_session',
    });

    queries.current.clones = failedQuery;
    sources.rerender();
    expect(sources.view.failed).toBe(false);
    expect(repositories(sources.view.rows).map((row) => row.clone.kind)).toEqual([
      'unknown',
      'unknown',
      'unknown',
    ]);
  });

  it('searches and pages the rows it built, and the footer still counts them all', async () => {
    const { view } = mount();

    const searched = await view.load({ filters: { [SOURCES_FILTER_KEYS.search]: { value: 'ACME' } } });
    expect(searched.results.map(pathOf)).toEqual(['acme/api', 'acme/web']);
    expect(searched.total).toBe(2);

    const second = await view.load({ pagination: { page: 2, limit: 2 } });
    expect(second.results.map(pathOf)).toEqual(['lab/tool']);
    expect(second.total).toBe(3);
    expect(view.footer.sources).toBe(3);
  });

  it.each<Key>(['config', 'nodes', 'connections', 'activity', 'specs', 'documents'])(
    'is not ready until the %s read has answered or failed',
    (read) => {
      if (read === 'config') config.current.loading = true;
      else if (read === 'documents') studio.current.loading = true;
      else queries.current[read] = pending;
      expect(mount().view.ready).toBe(false);
    }
  );

  it('fails on the config or the repository nodes, and shows gaps for the other reads', () => {
    queries.current.activity = failedQuery;
    queries.current.specs = failedQuery;
    studio.current.failed = true;
    const sources = mount();

    expect(sources.view.failed).toBe(false);
    expect(sources.view.rows[0]).toMatchObject({ specs: null, activity: null });
    expect(sources.view.footer).toEqual({ sources: 3, specs: null, openPullRequests: null });

    queries.current.nodes = failedQuery;
    sources.rerender();
    expect(sources.view.failed).toBe(true);

    answerAll();
    config.current = { config: null, loading: false, unset: false, failed: true };
    sources.rerender();
    expect(sources.view.failed).toBe(true);
  });

  it.each([
    ['its kit does not apply', { notInstalled: true }],
    ['its gear does not run', { status: 404 }],
  ])('lists the sources with no activity, and does not fail, where the sync is not here: %s', (_why, error) => {
    queries.current.nodes = { ...failedQuery, error };
    queries.current.activity = { ...failedQuery, error };
    queries.current.clones = { ...failedQuery, error };
    const { view } = mount();
    expect(view.failed).toBe(false);
    expect(view.syncAbsent).toBe(true);
    expect(view.rows).toHaveLength(3);
    expect(view.rows[0]).toMatchObject({ activity: null });
    // No row reads Not synced, so none is counted as never synced or offers Sync now.
    expect(repositories(view.rows).map((row) => row.lastSync.kind)).toEqual(['absent', 'absent', 'absent']);
    expect(neverSynced(view.rows)).toBe(0);
    expect(repositories(view.rows).flatMap((row) => sourceRowMenu(row, true)).map((item) => item.kind)).not.toContain(
      'sync_now'
    );

    queries.current.nodes = { ...failedQuery, error: { status: 503 } };
    const failing = mount().view;
    expect(failing.failed).toBe(true);
    expect(failing.syncAbsent).toBe(false);
  });

  it('with no config written yet, is ready with no rows and does not fail', () => {
    config.current = { config: null, loading: false, unset: true, failed: false };
    const { view } = mount();

    expect(view.ready).toBe(true);
    expect(view.failed).toBe(false);
    expect(view.rows).toEqual([]);
    expect(view.footer.sources).toBe(0);
  });

  it('with the connections unread, reads no row as Not connected and takes the provider from the node', () => {
    queries.current.connections = failedQuery;
    const { view } = mount();

    expect(view.failed).toBe(false);
    expect(repositories(view.rows).map((row) => [row.provider, row.lastSync.kind])).toEqual([
      ['github', 'synced'],
      [null, 'not_synced'],
      [null, 'not_synced'],
    ]);
  });

  it('reads the nodes, the activity and the specs again when a sync settles', () => {
    lines.current = [importLine('r-old', 'failed')];
    const sources = mount();
    expect(rereads()).toEqual([]);

    lines.current = [importLine('r-1', 'running')];
    sources.rerender();
    expect(rereads()).toEqual([]);

    lines.current = [importLine('r-1', 'succeeded')];
    sources.rerender();
    expect(rereads()).toEqual(['nodes', 'activity', 'specs']);
  });

  it('does not read again for a line that never had a run', () => {
    const sources = mount();

    lines.current = [importLine(null, 'unsyncable')];
    sources.rerender();
    lines.current = [importLine(null, 'failed')];
    sources.rerender();
    expect(rereads()).toEqual([]);
  });

  it('does not read again for a sync that settles as the project changes', () => {
    lines.current = [importLine('r-1', 'running')];
    const sources = mount();

    lines.current = [importLine('r-1', 'succeeded')];
    sources.rerender('p-2');
    expect(rereads()).toEqual([]);
  });

  it("reads the project's sync runs, and again when a line's run starts or moves", () => {
    const sources = mount();
    expect(asked).toContainEqual('runs');
    expect(invalidate).not.toHaveBeenCalled();

    lines.current = [importLine('r-1', 'running')];
    sources.rerender();
    lines.current = [importLine('r-1', 'running')];
    sources.rerender();
    lines.current = [importLine('r-1', 'succeeded')];
    sources.rerender();
    const runs = invalidate.mock.calls.filter(([query]) => (query as { key: string }).key === 'runs');
    expect(runs.map(([query]) => (query as { params: unknown }).params)).toEqual([
      { taskType: 'artifact.ingest', projectId: 'p-1', limit: 200, organizationId: 'org-1' },
      { taskType: 'artifact.ingest', projectId: 'p-1', limit: 200, organizationId: 'org-1' },
    ]);
  });

  it("shows each source's last sync run from the listing, and nothing of it when the listing fails", () => {
    queries.current.runs = answered({
      items: [
        {
          id: 'r-9',
          state: 'failed',
          payload: { project_id: 'p-1', repo_full_path: 'acme/web' },
          attempts: 3,
          progress: null,
          summary: null,
          result: null,
          last_error: 'acme/web: attempt 1 never reported back',
          created_at: '2026-11-26T07:00:00Z',
          started_at: '2026-11-26T07:01:00Z',
          finished_at: '2026-11-26T07:13:00Z',
        },
      ],
      total: 1,
    });
    const { view } = mount();
    const web = repositories(view.rows).find((row) => row.fullPath === 'acme/web');
    expect(web?.syncRun).toMatchObject({
      runId: 'r-9',
      status: 'failed',
      detail: 'attempt 1 never reported back',
      attempts: 3,
    });
    expect(repositories(view.rows).find((row) => row.fullPath === 'acme/api')?.syncRun).toBeNull();

    queries.current.runs = failedQuery;
    const again = mount();
    expect(again.view.ready).toBe(true);
    expect(repositories(again.view.rows).every((row) => row.syncRun === null)).toBe(true);
  });

  it("loads the grid again when the rows change, the phase a sync shows among them, but not for its first load or a count it does not show", () => {
    const sources = mount();
    expect(triggerLoad).not.toHaveBeenCalled();

    const running = { repo: 'acme/web', runId: 'r-1', status: 'running', reason: null, cancelling: false };
    lines.current = [{ ...running, phase: 'fetching' }];
    sources.rerender();
    expect(triggerLoad).toHaveBeenCalledTimes(1);
    expect(repositories(sources.view.rows)[1].sync).toEqual({
      kind: 'in_flight',
      cancelling: false,
      canCancel: true,
    });

    // The phase is the cell's live progress text.
    lines.current = [{ ...running, phase: 'storing' }];
    sources.rerender();
    expect(triggerLoad).toHaveBeenCalledTimes(2);
    expect(repositories(sources.view.rows)[1].syncRun).toMatchObject({ status: 'running', detail: 'storing' });

    lines.current = [{ ...running, phase: 'storing', stored: 40 }];
    sources.rerender();
    expect(triggerLoad).toHaveBeenCalledTimes(2);
  });

  it('adds the Uploaded files row after the sources, found by its name, and counts it', async () => {
    studio.current.own = [{ created_at: '2026-10-20T10:00:00Z' }, { created_at: '2026-10-21T10:00:00Z' }];
    const { view } = mount();

    expect(view.rows.map(pathOf)).toEqual(['acme/api', 'acme/web', 'lab/tool', 'uploads']);
    expect(view.footer).toEqual({ sources: 4, specs: 14, openPullRequests: 2 });
    const searched = await view.load({ filters: { [SOURCES_FILTER_KEYS.search]: { value: 'upload' } } });
    expect(searched.results.map(pathOf)).toEqual(['uploads']);
  });

  it('with no workspace, asks for no documents and leaves the specs count missing', () => {
    const { view } = mount(null);

    expect(view.ready).toBe(true);
    expect(view.rows).toHaveLength(3);
    expect(view.footer.specs).toBeNull();
    expect(asked).not.toContain('documents');
  });

  it('reads the config and the repository nodes again on retry', () => {
    const { view } = mount();

    view.retry();
    expect(invalidate.mock.calls.map(([query]) => [query.key, query.params])).toEqual([
      ['config', { tenantId: 'p-1', metadataType: 'project-config' }],
      ['nodes', { scope: 'p-1', type: 'repo', limit: 200 }],
    ]);
  });
});
