import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { FRONTX_SHARED_PROPERTY_LANGUAGE, FRONTX_SHARED_PROPERTY_THEME } from '@gears-frontx/react';
import { createMfeBridgeFixture, stubResizeObserver } from '@constructor-studio/shell-sdk/testing';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import type { SpecModelIssueRow } from '../../api/types';

// The kit's DataGrid measures its header.
stubResizeObserver();

beforeAll(() => {
  // jsdom has none, and the kit's filter tags build one on a click.
  globalThis.PointerEvent ??= MouseEvent as unknown as typeof PointerEvent;
});

const { translations, service, scope, sendToHost, openProfileModelKeys, poll } = vi.hoisted(() => ({
  translations: vi.fn(),
  /** The tick the screen polls with while a build runs, `null` while it polls nothing. */
  poll: { tick: null as (() => void) | null },
  scope: { project: 'p1' as string | null, workspace: { id: 'w1' } as { id: string } | null },
  service: {} as Record<string, unknown>,
  sendToHost: vi.fn(),
  openProfileModelKeys: vi.fn(),
}));

vi.mock('../../i18n', () => ({ useIssuesTranslations: translations }));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
  // The shared kit-absent state reads its own words and the bridge.
  useScreenTranslations: () => ({ isLoaded: true }),
  useTranslation: () => ({ language: 'en', t: (key: string) => key }),
  useMfeBridge: () => null,
  useSharedProperty: (id: string) =>
    id.includes('context.project.') ? scope.project : id.includes('context.workspace.') ? scope.workspace : 'default',
}));

vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  sendToHost,
  usePollWhileVisible: (fn: () => void, _ms: number, enabled = true) => {
    poll.tick = enabled ? fn : null;
  },
}));
vi.mock('@constructor-studio/assistant-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/assistant-shared')>()),
  openProfileModelKeys,
}));

import { IssuesScreen } from './IssuesScreen';

const query = (value: unknown) => () => ({ fetch: () => Promise.resolve(value) });

const finding: SpecModelIssueRow = {
  key: 'f:fp',
  kind: 'finding',
  label: 'Problem',
  group: 'blocks',
  tone: 'bad',
  concern: false,
  title: 'ADR-0040 is cited, but there is no ADR numbered 40',
  hint: 'A document points at something that does not exist.',
  sides: [{ path: 'docs/a.md', line_start: 4, quote: 'See ADR-0040.' }],
  fingerprint: 'fp',
  rule: 'reference.dangling',
  decision: null,
  edit: null,
  decide: [],
  requirement_id: null,
  issue_url: null,
  actions: ['confirm', 'dismiss', 'create_issue'],
  done: false,
};

const assumption: SpecModelIssueRow = {
  ...finding,
  key: 'a:FR-2',
  kind: 'assumption',
  label: 'Assumption',
  group: 'look',
  tone: 'warn',
  title: 'Users sign in with GitHub',
  hint: 'Rests on an assumption.',
  sides: [{ path: 'docs/prd.md', line_start: 9, line_end: 9 }],
  fingerprint: null,
  rule: null,
  requirement_id: 'FR-2',
  issue_url: 'https://github.com/o/r/issues/7',
  actions: ['trace'],
};

function bridge() {
  return createMfeBridgeFixture({
    domainId: 'd',
    instanceId: 'i',
    initialProperties: { [FRONTX_SHARED_PROPERTY_THEME]: 'default', [FRONTX_SHARED_PROPERTY_LANGUAGE]: 'en' },
  }).bridge;
}

const text = (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key);

describe('IssuesScreen', () => {
  const decide = vi.fn(() => Promise.resolve({ fingerprint: 'fp', decision: 'confirmed' }));
  const createIssue = vi.fn(() => Promise.resolve({ number: 8, url: 'https://github.com/o/r/issues/8' }));
  const review = vi.fn(() => Promise.resolve({ items: [], total: 0 }));
  const issues = vi.fn(() => Promise.resolve({ items: [finding, assumption], total: 2, by_group: { blocks: 1, look: 1 } }));
  const docQuality = vi.fn(
    (): Promise<{ items: unknown[]; total: number; by_kind: Record<string, number> }> =>
      Promise.resolve({
      items: [
        {
          key: 'nd:invoice',
          kind: 'nodefinition',
          label: 'No definition',
          title: 'Invoice has no definition',
          hint: '3 facts describe it.',
          sides: [{ path: 'docs/b.md', line_start: 2 }],
          edit: { name: 'Invoice', definition: 'An Invoice holds total.', fields: [], relations: [] },
          entity: 'invoice',
          issue_url: null,
          actions: ['save_entity', 'create_issue'],
        },
      ],
      total: 1,
      by_kind: { nodefinition: 1 },
    })
  );

  beforeEach(() => {
    translations.mockReturnValue({
      t: Object.assign(text, { count: (key: string, count: number) => `${key} ${count}` }),
      loading: false,
    });
    scope.project = 'p1';
    Object.assign(service, {
      model: query({
        build: { running: false, documents: 2, done: 2, candidates: 0, judged: 0 },
        documents: [{ path: 'docs/a.md', revision: 'r1', state: 'extracted', facts: 0, dropped: 0 }],
        facts: [],
        unread_documents: 0,
      }),
      issues,
      readiness: query({ total: 4, cited: 1, reasoned: 0, open: 2, blocking: 1, ready: false }),
      docQuality,
      buildEstimate: query({ documents: 0 }),
      decideFinding: vi.fn(() => ({ fetch: decide })),
      createIssue: { fetch: createIssue },
      review: { fetch: review },
    });
  });

  afterEach(() => {
    vi.clearAllMocks();
    delete service.keys;
    delete service.buildState;
    poll.tick = null;
  });

  it("says what stops a build and lists the server's queue with its status", async () => {
    render(<IssuesScreen bridge={bridge()} />);
    expect(await screen.findByText('verdict_blocking 1')).toBeTruthy();
    expect(screen.getByText(/verdict_cited/)).toBeTruthy();
    expect(screen.getByText(/verdict_not_built/)).toBeTruthy();
    expect(screen.getAllByText('kind_problem').length).toBeGreaterThan(0);
    expect(screen.getByText('status_blocks')).toBeTruthy();
    // An issue already opened shows instead of the group, and is not offered again.
    expect(screen.getByText(/issue_number/)).toBeTruthy();
    // The finding and the server's documentation row each offer one.
    expect(screen.getAllByText('create_issue')).toHaveLength(2);
  });

  it("lists the server's documentation rows after the queue, and hides one once its entity is saved", async () => {
    const saveEntity = vi.fn(() =>
      Promise.resolve({ path: 'docs/domain-model.md', branch: 'studio/domain-model', commit_sha: 'abc' })
    );
    Object.assign(service, { saveEntity: vi.fn(() => ({ fetch: saveEntity })) });
    render(<IssuesScreen bridge={bridge()} />);
    fireEvent.click(await screen.findByText('Invoice has no definition'));
    expect(docQuality).toHaveBeenCalledWith('p1');
    fireEvent.click(screen.getByText('save_definition'));
    await waitFor(() =>
      expect(saveEntity).toHaveBeenCalledWith({
        name: 'Invoice',
        definition: 'An Invoice holds total.',
        fields: [],
        relations: [],
      })
    );
    await waitFor(() => expect(screen.queryByText('Invoice has no definition')).toBeNull());
  });

  it('opens a finding, and a decision on it goes to the server and reads the queue again', async () => {
    render(<IssuesScreen bridge={bridge()} />);
    fireEvent.click(await screen.findByText(finding.title));
    fireEvent.click(screen.getByText('real'));
    await waitFor(() => expect(decide).toHaveBeenCalledWith({ project_id: 'p1', decision: 'confirmed' }));
    expect(service.decideFinding).toHaveBeenCalledWith('fp');
    await waitFor(() => expect(issues).toHaveBeenCalledTimes(2));
    // The passage opens in the editor through the shell.
    fireEvent.click(screen.getByText('docs/a.md:4'));
    expect(sendToHost).toHaveBeenCalledWith(
      expect.anything(),
      expect.objectContaining({ payload: expect.objectContaining({ kind: 'file', path: 'docs/a.md', projectId: 'p1' }) })
    );
  });

  it('opens an issue for a row and records it under the row key', async () => {
    render(<IssuesScreen bridge={bridge()} />);
    // The finding's row first; the documentation's row after it.
    fireEvent.click((await screen.findAllByText('create_issue'))[0]);
    fireEvent.click(screen.getByText('open_issue'));
    await waitFor(() =>
      expect(createIssue).toHaveBeenCalledWith(
        expect.objectContaining({ project_id: 'p1', title: finding.title, assignees: [] })
      )
    );
    await waitFor(() =>
      expect(review).toHaveBeenCalledWith({
        project_id: 'p1',
        items: [{ fact_key: 'iss:f:fp', state: 'opened', path: '', revision: '', note: 'https://github.com/o/r/issues/8' }],
      })
    );
  });

  it('filters by group', async () => {
    render(<IssuesScreen bridge={bridge()} />);
    await screen.findByText(finding.title);
    fireEvent.click(screen.getByRole('button', { name: /filter_group/ }));
    // Only the groups that have rows are offered, each with its count.
    expect(screen.queryByRole('radio', { name: /filter_decided/ })).toBeNull();
    fireEvent.click(await screen.findByRole('radio', { name: 'filter_look (1)' }));
    await waitFor(() => expect(screen.queryByText(finding.title)).toBeNull());
    expect(screen.getByText(assumption.title)).toBeTruthy();
  });

  it('narrows the rows by the search, and says when nothing matches', async () => {
    render(<IssuesScreen bridge={bridge()} />);
    await screen.findByText(finding.title);
    fireEvent.change(screen.getByPlaceholderText('search'), { target: { value: 'invoice' } });
    await waitFor(() => expect(screen.queryByText(finding.title)).toBeNull());
    expect(screen.getByText('Invoice has no definition')).toBeTruthy();
    fireEvent.change(screen.getByPlaceholderText('search'), { target: { value: 'nothing like it' } });
    expect(await screen.findByText('nothing_matches')).toBeTruthy();
  });

  it('closes an opened row on a second click of the row, not on a click inside what it opened', async () => {
    render(<IssuesScreen bridge={bridge()} />);
    fireEvent.click(await screen.findByText(finding.title));
    fireEvent.click(await screen.findByText('real'));
    expect(screen.getByText('real')).toBeTruthy();
    // The row's own title comes first; what opened under it repeats it.
    fireEvent.click(screen.getAllByText(finding.title)[0]);
    await waitFor(() => expect(screen.queryByText('real')).toBeNull());
  });

  it('says every reference resolves when nothing is queued and the model is not built', async () => {
    issues.mockResolvedValueOnce({ items: [], total: 0, by_group: { blocks: 0, look: 0 } });
    docQuality.mockResolvedValueOnce({ items: [], total: 0, by_kind: {} });
    render(<IssuesScreen bridge={bridge()} />);
    expect(await screen.findByText('empty_unbuilt')).toBeTruthy();
    expect(screen.getByText('empty_unbuilt_body')).toBeTruthy();
  });

  it('shows why the queue could not be read', async () => {
    issues.mockRejectedValueOnce(new Error('503 the documents gear is down'));
    render(<IssuesScreen bridge={bridge()} />);
    expect((await screen.findByRole('alert')).textContent).toContain('503 the documents gear is down');
    // Try again reads it all again.
    fireEvent.click(screen.getByRole('button', { name: 'retry' }));
    expect(await screen.findByText(finding.title)).toBeTruthy();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('says the kit is not installed, not that the queue failed, on KIT_NOT_INSTALLED', async () => {
    issues.mockRejectedValueOnce(
      Object.assign(new Error('Request failed with status code 400'), {
        response: {
          status: 400,
          data: { context: { violations: [{ type: 'KIT_NOT_INSTALLED', subject: 'project-domain-model', description: 'not here' }] } },
        },
      })
    );
    render(<IssuesScreen bridge={bridge()} />);
    await waitFor(() => expect(document.querySelector('[data-kit-absent="project-domain-model"]')).toBeTruthy());
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('with no key says so once, turns the build off, and "Add a key" opens the profile', async () => {
    const refusal =
      'No anthropic, openai or token-factory key for you: add one to your Studio profile, or connect one (for yourself or this workspace) under Connections.';
    Object.assign(service, {
      // `useModelKeys` reads `keys.fetch`: the person has none.
      keys: query({ items: [], total: 0 })(),
      model: query({
        build: { running: false, documents: 2, done: 0, candidates: 0, judged: 0, error: refusal },
        documents: [{ path: 'docs/a.md', revision: 'r1', state: 'extracted', facts: 0, dropped: 0 }],
        facts: [],
        unread_documents: 0,
      }),
    });
    render(<IssuesScreen bridge={bridge()} />);
    await waitFor(() => expect(document.querySelector('[data-model-key-add]')).toBeTruthy());
    const build = document.querySelector('[data-build-button]') as HTMLButtonElement;
    expect(build.disabled).toBe(true);
    expect(build.title).toBe('build_no_key_title');
    expect(screen.queryByText(/No anthropic/)).toBeNull();
    expect(document.querySelector('[data-build-line]')).toBeNull();
    fireEvent.click(document.querySelector('[data-model-key-add]')!);
    expect(openProfileModelKeys).toHaveBeenCalledTimes(1);
  });

  it('while a build runs polls where it stands alone, and reads everything again once when it stops', async () => {
    const running = { running: true, documents: 2, done: 1, candidates: 0, judged: 0 };
    const servedModel = (build: typeof running) => ({
      build,
      documents: [{ path: 'docs/a.md', revision: 'r1', state: 'extracted', facts: 0, dropped: 0 }],
      facts: [],
      unread_documents: 0,
    });
    const modelFetch = vi.fn((_options?: { staleTime?: number }) => Promise.resolve(servedModel(running)));
    const buildFetch = vi.fn(() => Promise.resolve({ ...running, done: 2 }));
    const estimateFetch = vi.fn((_options?: { staleTime?: number }) => Promise.resolve({ documents: 0 }));
    Object.assign(service, {
      model: () => ({ fetch: modelFetch }),
      buildState: () => ({ fetch: buildFetch }),
      buildEstimate: () => ({ fetch: estimateFetch }),
    });
    render(<IssuesScreen bridge={bridge()} />);
    await waitFor(() => expect(poll.tick).not.toBeNull());
    expect(modelFetch).toHaveBeenCalledTimes(1);
    // The first read shares an answer a few seconds old.
    expect(modelFetch.mock.calls[0][0]?.staleTime).toBeGreaterThan(0);
    expect(issues).toHaveBeenCalledTimes(1);

    poll.tick?.();
    await waitFor(() => expect(buildFetch).toHaveBeenCalledTimes(1));
    // Still running: the model, the queue and the doc quality were not read again.
    expect(modelFetch).toHaveBeenCalledTimes(1);
    expect(issues).toHaveBeenCalledTimes(1);
    expect(docQuality).toHaveBeenCalledTimes(1);
    // Read once before the first answer said a build runs, and not while it does.
    expect(estimateFetch).toHaveBeenCalledTimes(1);

    buildFetch.mockResolvedValue({ ...running, running: false, done: 2 });
    modelFetch.mockResolvedValue(servedModel({ ...running, running: false, done: 2 }));
    poll.tick?.();
    await waitFor(() => expect(modelFetch).toHaveBeenCalledTimes(2));
    // Once it stopped: everything again, the model fresh.
    expect(modelFetch.mock.calls[1][0]).toEqual({ staleTime: 0 });
    await waitFor(() => expect(issues).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(poll.tick).toBeNull());
    // The estimate the ended build changed is read fresh.
    await waitFor(() => expect(estimateFetch).toHaveBeenCalledTimes(2));
    expect(estimateFetch.mock.calls[1][0]).toEqual({ staleTime: 0 });
  });

  it('asks for a project when none is open', () => {
    scope.project = null;
    render(<IssuesScreen bridge={bridge()} />);
    expect(screen.getByText('no_project')).toBeTruthy();
  });
});
