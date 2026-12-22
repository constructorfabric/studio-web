import React, { useCallback, useEffect, useLayoutEffect, useMemo, useRef } from 'react';
import { apiRegistry, useApiQuery, useQueryCache } from '@gears-frontx/react';
import {
  useDataGrid,
  type DataGridLoadContext,
  type DataGridLoadResult,
} from '@gears-frontx/ui-kit';
import {
  AccountsApiService,
  ConnectorsApiService,
  StudioTasksApiService,
  kitAbsent,
  projectConnectionsParams,
  responseStatus,
} from '@constructor-studio/mfe-shared';
import { TEXT_SEARCH_FILTER_KEY } from '@constructor-studio/mfe-shared/grid';
import { ArtifactIngestApiService } from '@constructor-studio/mfe-shared/artifacts';
import { DocumentsApiService } from '@constructor-studio/project-specs-shared/documents';
import { INGEST_TASK_TYPE, inFlight, useProjectImport } from '@constructor-studio/mfe-shared/artifacts/sync';
import {
  buildSourceRows,
  filterSourceRows,
  sourcesFooter,
  type SourceImportLine,
  type SourcesAnswers,
  type SourcesFooter,
  type SourcesTableRow,
} from '../model/sourceRows';
import { repositoryNodesParams } from '@constructor-studio/mfe-shared/artifacts/read';
import { projectConfigQuery, useProjectConfig } from '@constructor-studio/mfe-shared';
import { useProjectDocuments } from '@constructor-studio/project-specs-shared/documents/read';

export const SOURCES_FILTER_KEYS = {
  search: TEXT_SEARCH_FILTER_KEY,
} as const;

export interface SourcesLoad {
  ready: boolean;
  failed: boolean;
  /** The repository sync is not here: the rows say nothing of a sync, and the footer counts none. */
  syncAbsent: boolean;
  rows: SourcesTableRow[];
  footer: SourcesFooter;
  windowDays: number | null;
  retry: () => void;
  load: (context: DataGridLoadContext) => Promise<DataGridLoadResult<SourcesTableRow>>;
  rowsBridge: React.ReactElement;
}

const RowsBridge: React.FC<{ rowsKey: string }> = ({ rowsKey }) => {
  const grid = useDataGrid();
  const shown = useRef(rowsKey);
  useEffect(() => {
    if (shown.current === rowsKey) return;
    shown.current = rowsKey;
    void grid.triggerLoad();
  }, [grid, rowsKey]);
  return null;
};

function settledSyncsOf(lines: readonly SourceImportLine[]): string {
  return lines
    .filter((line) => line.runId !== null && !inFlight(line.status))
    .map((line) => `${line.repo}:${line.runId}:${line.status}`)
    .join('\n');
}

/** Each line's run and where it stands: a new run, or one that moved, is news for the runs' listing. */
function runStatesOf(lines: readonly SourceImportLine[]): string {
  return lines
    .filter((line) => line.runId !== null)
    .map((line) => `${line.runId}:${line.status}:${line.lastError ?? ''}`)
    .join('\n');
}

/** The most runs one read lists (the gear's ceiling); newest first, it reaches every source's last. */
const RUNS_PAGE = 200;

/**
 * Whether a read of the repository sync failed because the sync is not here:
 * its kit does not apply (`KIT_NOT_INSTALLED`), or its gear does not run (a
 * 404: the listing never answers one for a project it holds nothing of). The
 * sync is a kit's (ADR-0079): without it the sources are listed with no
 * activity and no sync state, not as a failure.
 */
function syncAbsent(error: unknown): boolean {
  return kitAbsent(error) !== null || responseStatus(error) === 404;
}

/** Calls `onChange` when `key` changes after the first render. */
function useOnChange(key: string, onChange: () => void): void {
  const seen = useRef(key);
  useEffect(() => {
    if (seen.current === key) return;
    seen.current = key;
    onChange();
  }, [key, onChange]);
}

function useOnSyncSettled(projectId: string, settledSyncs: string, onSettled: () => void): void {
  const seen = useRef<{ projectId: string; syncs: Set<string> } | null>(null);
  useEffect(() => {
    const previous = seen.current;
    const current = new Set(settledSyncs ? settledSyncs.split('\n') : []);
    seen.current = { projectId, syncs: current };
    if (previous?.projectId !== projectId) return;
    const newlySettled = [...current].some((sync) => !previous.syncs.has(sync));
    if (newlySettled) onSettled();
  }, [projectId, settledSyncs, onSettled]);
}

// @cpt-dod:cpt-studiofrontend-dod-project-sources-reads:p1
// @cpt-dod:cpt-studiofrontend-dod-project-sources-gaps:p1
// @cpt-dod:cpt-studiofrontend-dod-project-sources-search:p1
/**
 * `uploadsName` is the "Uploaded files" row's name, which the search matches.
 * `orgId` is the organization the project's syncs are filed under.
 */
export function useSourcesLoad(
  projectId: string,
  workspaceId: string | null,
  uploadsName: string,
  orgId: string | null = null
): SourcesLoad {
  const accounts = apiRegistry.getService(AccountsApiService);
  const ingest = apiRegistry.getService(ArtifactIngestApiService);
  const documents = apiRegistry.getService(DocumentsApiService);
  const connectors = apiRegistry.getService(ConnectorsApiService);
  const tasks = apiRegistry.getService(StudioTasksApiService);
  const cache = useQueryCache();

  const config = useProjectConfig(projectId);
  const nodesParams = useMemo(() => repositoryNodesParams(projectId, orgId), [projectId, orgId]);
  const nodes = useApiQuery(ingest.nodes(nodesParams));
  // The project's own connections and its organization's (#1043).
  const connections = useApiQuery(connectors.connections(projectConnectionsParams(projectId)));
  const activity = useApiQuery(ingest.sourceActivity({ scope: projectId }));
  const specs = useApiQuery(documents.specsPerSource({ scope: projectId }));
  // Whether each source could be cloned (#1071). Extra: unread, the rows say nothing of it.
  const clones = useApiQuery(ingest.cloneStatus({ project_id: projectId }));
  // Each source's last sync, however it ended (the "Last sync" cell's status). Extra: unread, the rows say only the date.
  const runsParams = useMemo(
    () => ({
      taskType: INGEST_TASK_TYPE,
      projectId,
      limit: RUNS_PAGE,
      ...(orgId ? { organizationId: orgId } : {}),
    }),
    [projectId, orgId]
  );
  const runs = useApiQuery(tasks.runs(runsParams), { staleTime: 0 });
  const studio = useProjectDocuments(workspaceId, projectId);
  const { repos: lines } = useProjectImport(projectId);
  const absent = nodes.isError && syncAbsent(nodes.error);

  const answers = useMemo<SourcesAnswers>(
    () => ({
      sources: config.config?.sources ?? [],
      nodes: nodes.data?.nodes ?? [],
      connections: connections.isError ? null : (connections.data?.items ?? []),
      activity: activity.isError ? null : (activity.data ?? null),
      specs: specs.isError ? null : (specs.data ?? null),
      lines,
      // Without a workspace they cannot be read either.
      uploads: workspaceId === null || studio.failed ? null : studio.own,
      clones: clones.isError ? null : (clones.data?.items ?? null),
      runs: runs.isError ? null : (runs.data?.items ?? null),
      syncAbsent: absent,
    }),
    [
      config.config,
      nodes.data,
      connections.isError,
      connections.data,
      activity.isError,
      activity.data,
      specs.isError,
      specs.data,
      lines,
      workspaceId,
      studio.failed,
      studio.own,
      clones.isError,
      clones.data,
      runs.isError,
      runs.data,
      absent,
    ]
  );
  const rows = useMemo(() => buildSourceRows(answers), [answers]);
  const footer = useMemo(() => sourcesFooter(rows, answers), [rows, answers]);

  const rowsKey = useMemo(() => JSON.stringify(rows), [rows]);

  // A repository's numbers move when its sync ends; nothing pushes them.
  const refetchAfterSync = useCallback(() => {
    void cache.invalidate(ingest.nodes(nodesParams));
    void cache.invalidate(ingest.sourceActivity({ scope: projectId }));
    void cache.invalidate(documents.specsPerSource({ scope: projectId }));
  }, [cache, ingest, documents, nodesParams, projectId]);
  useOnSyncSettled(projectId, settledSyncsOf(lines), refetchAfterSync);

  // The live lines move first; the listing adds the tries and times of the same run.
  const refetchRuns = useCallback(() => {
    void cache.invalidate(tasks.runs(runsParams));
  }, [cache, tasks, runsParams]);
  useOnChange(runStatesOf(lines), refetchRuns);

  const retry = useCallback(() => {
    void cache.invalidate(projectConfigQuery(accounts, projectId));
    void cache.invalidate(ingest.nodes(nodesParams));
  }, [cache, accounts, ingest, nodesParams, projectId]);

  const rowsRef = useRef(rows);
  const uploadsNameRef = useRef(uploadsName);
  useLayoutEffect(() => {
    rowsRef.current = rows;
    uploadsNameRef.current = uploadsName;
  }, [rows, uploadsName]);

  const load = useCallback(
    async (context: DataGridLoadContext): Promise<DataGridLoadResult<SourcesTableRow>> => {
      const search: string = context.filters?.[SOURCES_FILTER_KEYS.search]?.value ?? '';
      const shown = filterSourceRows(rowsRef.current, search, uploadsNameRef.current);
      const { page, limit } = context.pagination ?? { page: 1, limit: shown.length };
      return { results: shown.slice((page - 1) * limit, page * limit), total: shown.length };
    },
    []
  );

  return {
    ready:
      !config.loading &&
      !nodes.isLoading &&
      !connections.isLoading &&
      !activity.isLoading &&
      !specs.isLoading &&
      !studio.loading,
    failed: config.failed || (nodes.isError && !absent),
    syncAbsent: absent,
    rows,
    footer,
    windowDays: answers.activity?.days ?? null,
    retry,
    load,
    rowsBridge: <RowsBridge rowsKey={rowsKey} />,
  };
}
