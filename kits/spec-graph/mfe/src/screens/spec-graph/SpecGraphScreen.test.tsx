import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { FRONTX_SHARED_PROPERTY_LANGUAGE, FRONTX_SHARED_PROPERTY_THEME } from '@gears-frontx/react';
import { createMfeBridgeFixture } from '@constructor-studio/shell-sdk/testing';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { translations, service, scope } = vi.hoisted(() => ({
  translations: vi.fn(),
  scope: { project: 'p1' as string | null, available: null as unknown },
  service: {} as Record<string, unknown>,
}));

vi.mock('../../i18n', () => ({ useSpecGraphTranslations: translations }));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
  useSharedProperty: (id: string) =>
    id.includes('context.project.') ? scope.project : id.includes('screens.available') ? scope.available : null,
}));

import { SpecGraphScreen } from './SpecGraphScreen';

const query = (value: unknown) => () => ({ fetch: () => Promise.resolve(value) });
const anchor = (line: number) => ({ section: null, line_start: line, line_end: line, quote: 'the passage' });
const finding = (id: string, gate: 'block' | 'advise', rule: string) => ({
  id,
  rule,
  detector: 'spec_graph',
  severity: gate === 'block' ? 'high' : 'medium',
  gate,
  title: `${rule} title`,
  message: `${rule} message`,
  anchor: anchor(4),
  related: [{ path: 'b.md', anchor: anchor(7) }],
  evidence: [],
  source: 'deterministic',
  suggestion: null,
});

function bridge() {
  return createMfeBridgeFixture({
    domainId: 'd',
    instanceId: 'i',
    initialProperties: { [FRONTX_SHARED_PROPERTY_THEME]: 'default', [FRONTX_SHARED_PROPERTY_LANGUAGE]: 'en' },
  }).bridge;
}

describe('SpecGraphScreen', () => {
  beforeEach(() => {
    translations.mockReturnValue({
      t: (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key),
      loading: false,
    });
    scope.project = 'p1';
    scope.available = null;
    for (const k of Object.keys(service)) delete service[k];
    // The graph's state above every view: an empty graph, no runs, one Git source.
    Object.assign(service, {
      ontology: query({ answer: { nodes: {}, edges: {}, counts: {} } }),
      runs: query({ items: [], total: 0 }),
      reviews: query({ items: [], total: 0 }),
      overview: query({ answer: { nodes: [], edges: [] } }),
      findings: query({ items: [], total: 0, dismissed: 0 }),
    });
  });

  it('shows a judge finding from the last run among the findings now, and opens those out of date', async () => {
    const judged = { ...finding('fp-j', 'advise', 'contradiction.value'), judged_at: '34ef07bfbc5d' };
    Object.assign(service, {
      project: query({
        project_id: 'p1',
        registered: true,
        project: { scope: '--docs-root docs --name shop .', repository: { ref: 'main' } },
      }),
      check: () => ({
        fetch: () =>
          Promise.resolve({
            revision: 'abc',
            count: 2,
            blocking: 1,
            dismissed: 0,
            documents: [{ path: 'a.md', detector: 'spec_graph', findings: [finding('fp-d', 'block', 'link.resolves'), judged] }],
            judged: { shown: 1, stale: 1, revision: ['34ef07bfbc5d'] },
            outdated_documents: [{ path: 'b.md', detector: 'spec_graph', findings: [finding('fp-o', 'advise', 'stale.superseded')] }],
          }),
      }),
    });
    render(<SpecGraphScreen bridge={bridge()} />);
    expect(await screen.findByText('judged_at {"revision":"34ef07b"}')).toBeTruthy();
    expect(screen.queryByText('stale.superseded title')).toBeNull();
    fireEvent.click(screen.getByText(/^judged_stale {"count":1}/));
    expect(screen.getByText('stale.superseded title')).toBeTruthy();
    expect(screen.getAllByText('dismiss')).toHaveLength(2); // an outdated one is only read
    // the deterministic finding carries no judge's mark
    expect(screen.getAllByText(/^judged_at /)).toHaveLength(1);
  });

  it('asks for a project when none is open', () => {
    scope.project = null;
    render(<SpecGraphScreen bridge={bridge()} />);
    expect(screen.getByText('no_project')).toBeTruthy();
  });

  it('offers the setup form for a project the service does not know', async () => {
    const setup = vi.fn(() => Promise.resolve({ project_id: 'p1', registered: true, project: null }));
    const start = vi.fn((..._args: unknown[]) => Promise.resolve({ run: { id: 'r1', job: 'index', state: 'queued' } }));
    Object.assign(service, {
      startRun: () => ({ fetch: start }),
      project: query({
        project_id: 'p1',
        registered: false,
        project: null,
        proposed_scope: '--docs-root docs --name shop gears/a',
        folders: [
          { path: 'docs', documents: 9, specs: 4, chosen: true },
          { path: 'gears/a/docs', documents: 2, specs: 2, chosen: true },
          { path: 'web/docs', documents: 1, specs: 0, chosen: false },
        ],
      }),
      setup: () => ({ fetch: setup }),
      check: () => ({ fetch: () => Promise.resolve({ revision: 'abc', count: 0, blocking: 0, dismissed: 0, documents: [] }) }),
    });
    render(<SpecGraphScreen bridge={bridge()} />);
    // the folders found in the repository, the proposed ones chosen
    expect(await screen.findByDisplayValue('shop')).toBeTruthy();
    const box = (path: string) => screen.getByRole('checkbox', { name: new RegExp(`^${path}( |$)`) }) as HTMLInputElement;
    expect(['docs', 'gears/a/docs', 'web/docs'].map((p) => box(p).checked)).toEqual([true, true, false]);
    expect(screen.getByText('--docs-root docs --name shop gears/a')).toBeTruthy();
    // another one by its path: Enter adds it, and does not send the form
    const other = screen.getByLabelText('setup_folder_other');
    fireEvent.change(other, { target: { value: '/plans/shop/' } });
    fireEvent.keyDown(other, { key: 'Enter' });
    expect(box('plans/shop').checked).toBe(true);
    fireEvent.click(box('web/docs'));
    expect(screen.getByText('--docs-root docs --docs-root plans/shop --name shop gears/a web')).toBeTruthy();
    // the parts are named by their paths: no name is asked for them alone
    fireEvent.click(box('docs'));
    fireEvent.click(box('plans/shop'));
    expect(box('plans/shop').checked).toBe(false);
    expect(screen.queryByText('setup_name')).toBeNull();
    expect(setup).not.toHaveBeenCalled();
    fireEvent.click(screen.getByText('setup_submit'));
    await waitFor(() => expect(setup).toHaveBeenCalledWith({ scope: 'gears/a web' }));
    // the graph is built at once: the structure and the deterministic findings, no model unless asked
    await waitFor(() => expect(start).toHaveBeenCalledWith({ job: 'index', params: { facts: false } }));
    expect(start).toHaveBeenCalledTimes(1);
    expect(await screen.findByText('nothing')).toBeTruthy();
  });

  it('shows the trace mode the last check ran in, and edits it in Settings as --trace in the scope', async () => {
    const setup = vi.fn((body: { scope: string }) =>
      Promise.resolve({ project_id: 'p1', registered: true, project: { scope: body.scope } }),
    );
    const start = vi.fn((..._args: unknown[]) => Promise.resolve({ run: { id: 'r1', job: 'index', state: 'queued' } }));
    Object.assign(service, {
      project: query({
        project_id: 'p1',
        registered: true,
        project: {
          scope: '--docs-root docs --name shop .',
          repository: { ref: 'main' },
          trace: { mode: 'mixed', asked: 'auto', share: 0.63, why: 'DESIGN/ADR name only 83 of 132 p1 requirements by id' },
        },
      }),
      check: () => ({ fetch: () => Promise.resolve({ revision: 'abc', count: 0, blocking: 0, dismissed: 0, documents: [] }) }),
      setup: () => ({ fetch: setup }),
      startRun: () => ({ fetch: start }),
      profile: query({ answer: { profile: { preset: 'cf-sdlc', sources: {} }, overrides: {}, errors: [] } }),
    });
    render(<SpecGraphScreen bridge={bridge()} />);
    const chip = await screen.findByText(/^trace_chip /);
    expect(chip.textContent).toContain('trace_mixed');
    expect(chip.getAttribute('title')).toBe('DESIGN/ADR name only 83 of 132 p1 requirements by id (63%)');
    fireEvent.click(screen.getByText('settings'));
    // the form opens on the project's documents, auto, without building unless the mode changes
    expect(await screen.findByDisplayValue('shop')).toBeTruthy();
    const radio = (mode: string) => screen.getByRole('radio', { name: new RegExp(`^trace_${mode} `) }) as HTMLInputElement;
    expect(radio('auto').checked).toBe(true);
    expect((screen.getByLabelText('setup_build') as HTMLInputElement).checked).toBe(false);
    fireEvent.click(radio('none'));
    expect(screen.getByText('--trace none --docs-root docs --name shop')).toBeTruthy();
    expect((screen.getByLabelText('setup_build') as HTMLInputElement).checked).toBe(true);
    fireEvent.click(screen.getByText('settings_save'));
    await waitFor(() => expect(setup).toHaveBeenCalledWith({ scope: '--trace none --docs-root docs --name shop' }));
    await waitFor(() => expect(start).toHaveBeenCalled());
    expect(await screen.findByText('nothing')).toBeTruthy();
  });

  it('reads the graph again when Settings closes: a run may have ended while the bar was away', async () => {
    const ontology = vi.fn(() => Promise.resolve({ answer: { nodes: {}, edges: {}, counts: {} } }));
    Object.assign(service, {
      ontology: () => ({ fetch: ontology }),
      project: query({
        project_id: 'p1',
        registered: true,
        project: { scope: '--docs-root docs --name shop .', repository: { ref: 'main' } },
      }),
      check: () => ({ fetch: () => Promise.resolve({ revision: 'abc', count: 0, blocking: 0, dismissed: 0, documents: [] }) }),
      profile: query({ answer: { profile: { preset: 'cf-sdlc', sources: {} }, overrides: {}, errors: [] } }),
    });
    render(<SpecGraphScreen bridge={bridge()} />);
    await waitFor(() => expect(ontology).toHaveBeenCalledTimes(1));
    fireEvent.click(await screen.findByText('settings'));
    fireEvent.click(await screen.findByText('settings_cancel'));
    await waitFor(() => expect(ontology).toHaveBeenCalledTimes(2));
  });

  it('builds the graph from the bar, and offers Show in graph only once it is built', async () => {
    const start = vi.fn((..._args: unknown[]) => Promise.resolve({ run: { id: 'r1', job: 'index', state: 'queued' } }));
    Object.assign(service, {
      project: query({ project_id: 'p1', registered: true, project: { repository: { ref: 'main' } } }),
      check: () => ({
        fetch: () =>
          Promise.resolve({
            revision: 'abc',
            count: 1,
            blocking: 1,
            dismissed: 0,
            documents: [{ path: 'docs/a.md', detector: 'spec_graph', findings: [finding('f1', 'block', 'link.resolves')] }],
          }),
      }),
      startRun: () => ({ fetch: start }),
    });
    render(<SpecGraphScreen bridge={bridge()} />);
    expect(await screen.findByText('status_empty')).toBeTruthy();
    expect(await screen.findByText('link.resolves title')).toBeTruthy();
    expect(screen.queryByText('show_in_graph')).toBeNull();
    fireEvent.click(screen.getByText('status_build'));
    await waitFor(() => expect(start).toHaveBeenCalledWith({ job: 'index', params: { facts: false } }));
    // with the model: one tick for its facts and both judges, over every pair
    start.mockClear();
    fireEvent.click(screen.getByLabelText('build_model'));
    fireEvent.click(screen.getByText('status_build'));
    await waitFor(() => expect(start).toHaveBeenCalledTimes(3));
    expect(start.mock.calls.map((c) => c[0])).toEqual([
      { job: 'index', params: { facts: true } },
      { job: 'contradictions', params: { cap: 2000 } },
      { job: 'realization', params: {} },
    ]);
  });

  it('labels a finding for calibration without hiding it, and shows the quality view', async () => {
    const label = vi.fn((..._args: unknown[]) => Promise.resolve({}));
    Object.assign(service, {
      project: query({ project_id: 'p1', registered: true, project: { repository: { ref: 'main' } } }),
      check: () => ({
        fetch: () =>
          Promise.resolve({
            revision: 'abc',
            count: 1,
            blocking: 1,
            dismissed: 0,
            documents: [{ path: 'docs/a.md', detector: 'spec_graph', findings: [finding('f1', 'advise', 'contradiction.value')] }],
          }),
      }),
      label: (_p: string, fp: string) => ({ fetch: (body: unknown) => label(fp, body) }),
      metrics: query({
        answer: {
          findings: { total: 3, block: 2, advise: 1, by_rule: { 'link.resolves (block)': 2, 'contradiction.value (advise)': 1 } },
          requirements_p1: { count: 10, realized_in_markup: 4, realized_with_judge: 5, share_in_markup: 0.4, share_with_judge: 0.5 },
          conflicting_pairs: { pairs: 2, passages_not_linked: 1, same_document: 0 },
        },
      }),
      calibration: query({
        answer: {
          rules: { 'contradiction.value': { real: 9, not: 1, unsure: 2, decided: 10, precision: 0.9, precision_lower_95: 0.6, may_block: false } },
          threshold: { min_labels: 10, min_precision_lower: 0.7 },
        },
      }),
    });
    render(<SpecGraphScreen bridge={bridge()} />);
    fireEvent.click(await screen.findByText('label'));
    fireEvent.click(screen.getByLabelText('verdict_unsure'));
    fireEvent.change(screen.getByLabelText('label_note'), { target: { value: 'two scopes' } });
    fireEvent.click(screen.getByText('label_save'));
    await waitFor(() =>
      expect(label).toHaveBeenCalledWith('f1', { verdict: 'unsure', rule: 'contradiction.value', note: 'two scopes' })
    );
    expect(await screen.findByText(/labelled/)).toBeTruthy();
    expect(screen.getByText('contradiction.value title')).toBeTruthy();       // still shown
    fireEvent.click(screen.getByText('view_quality'));
    expect(await screen.findByText('50%')).toBeTruthy();                     // p1 realized
    const rows = screen.getAllByRole('row').map((r) => r.textContent);
    expect(rows.find((r) => r?.includes('contradiction.value'))).toContain('9 / 1 / 2');
    expect(rows.find((r) => r?.includes('contradiction.value'))).toContain('90% (≥ 60%)');
  });

  it('prefills the proposed scope', async () => {
    const setup = vi.fn(() => Promise.resolve({ project_id: 'p1', registered: true, project: null }));
    const start = vi.fn((..._args: unknown[]) => Promise.resolve({ run: { id: 'r1', job: 'index', state: 'queued' } }));
    Object.assign(service, {
      project: query({
        project_id: 'p1',
        registered: false,
        project: null,
        proposed_scope: '--docs-root documentation/architecture --name learn',
      }),
      setup: () => ({ fetch: setup }),
      startRun: () => ({ fetch: start }),
      check: () => ({ fetch: () => Promise.resolve({ revision: 'abc', count: 0, blocking: 0, dismissed: 0, documents: [] }) }),
    });
    render(<SpecGraphScreen bridge={bridge()} />);
    expect(await screen.findByRole('checkbox', { name: 'documentation/architecture' })).toBeTruthy();
    expect(screen.getByDisplayValue('learn')).toBeTruthy();
    expect(screen.getByText('--docs-root documentation/architecture --name learn')).toBeTruthy();
    fireEvent.click(screen.getByText('setup_submit'));
    await waitFor(() =>
      expect(setup).toHaveBeenCalledWith({ scope: '--docs-root documentation/architecture --name learn' }),
    );
  });

  it('lists the findings now by document, blocking first; a dismissed one goes aside and comes back, a confirmed one stays', async () => {
    const decide = vi.fn((..._args: unknown[]) => Promise.resolve({}));
    const undecide = vi.fn((..._args: unknown[]) => Promise.resolve({}));
    Object.assign(service, {
      project: query({
        project_id: 'p1',
        registered: true,
        project: { repository: { ref: 'main' } },
      }),
      check: () => ({
        fetch: () =>
          Promise.resolve({
            revision: 'a92339a1a9b1b99e',
            count: 2,
            blocking: 1,
            dismissed: 0,
            documents: [
              { path: 'z.md', detector: 'spec_graph', findings: [finding('f2', 'advise', 'contradiction.value')] },
              { path: 'a.md', detector: 'spec_graph', findings: [finding('f1', 'block', 'link.resolves')] },
            ],
          }),
      }),
      decide: (projectId: string, fingerprint: string) => ({
        fetch: (body: unknown) => decide(projectId, fingerprint, body),
      }),
      undecide: (projectId: string, fingerprint: string) => ({ fetch: () => undecide(projectId, fingerprint) }),
    });
    render(<SpecGraphScreen bridge={bridge()} />);
    expect(await screen.findByText('link.resolves title')).toBeTruthy();
    const paths = screen.getAllByText(/^[az]\.md$/).map((e) => e.textContent);
    expect(paths).toEqual(['a.md', 'z.md']);
    expect(screen.getByText('a.md:4')).toBeTruthy();
    expect(screen.getAllByText('b.md:7')).toHaveLength(2);
    expect(screen.getByText(/main @ a92339a1a9b1/)).toBeTruthy();

    fireEvent.click(screen.getAllByText('dismiss')[0]);
    fireEvent.change(screen.getByLabelText('dismiss_reason'), { target: { value: 'meant' } });
    fireEvent.click(screen.getAllByText('dismiss')[0]);
    await waitFor(() =>
      expect(decide).toHaveBeenCalledWith('p1', 'f1', { decision: 'dismissed', rule: 'link.resolves', note: 'meant' })
    );
    await waitFor(() => expect(screen.queryByText('link.resolves title')).toBeNull());
    // the count opens the dismissed ones, with why, and each can be restored
    fireEvent.click(screen.getByText(/dismissed_one/));
    expect(screen.getByText('link.resolves title')).toBeTruthy();
    expect(screen.getByText(/ · meant$/)).toBeTruthy();
    fireEvent.click(screen.getByText('restore'));
    await waitFor(() => expect(undecide).toHaveBeenCalledWith('p1', 'f1'));
    await waitFor(() => expect(screen.queryByText(/dismissed_one/)).toBeNull());
    expect(screen.getByText('findings_many {"count":2}')).toBeTruthy();
    // real: still in the list and the counts, and says so
    fireEvent.click(screen.getAllByText('confirm')[0]);
    expect(await screen.findByText('decided_confirmed')).toBeTruthy();
    expect(screen.getByText('findings_many {"count":2}')).toBeTruthy();
  });

  it('says when the graph is behind the branch, and which findings it does not hold', async () => {
    Object.assign(service, {
      project: query({ project_id: 'p1', registered: true, project: null }),
      ontology: query({ answer: { nodes: {}, edges: {}, counts: { document: 1 } } }),
      runs: ({ job }: { job: string }) => ({
        fetch: () =>
          Promise.resolve({ items: job === 'index' ? [{ id: 'r', job, state: 'succeeded', revision: 'aaaaaaaaaaaa1' }] : [], total: 0 }),
      }),
      check: () => ({
        fetch: () =>
          Promise.resolve({
            revision: 'bbbbbbbbbbbb1',
            count: 2,
            blocking: 2,
            dismissed: 0,
            documents: [
              { path: 'a.md', detector: 'spec_graph', findings: [finding('old', 'block', 'link.resolves'), finding('new', 'block', 'anchor.resolves')] },
            ],
            not_in_graph: ['new'],
          }),
      }),
    });
    render(<SpecGraphScreen bridge={bridge()} />);
    expect(await screen.findByText('status_behind {"revision":"bbbbbbbbbbbb"}')).toBeTruthy();
    expect(await screen.findAllByText('show_in_graph')).toHaveLength(1);
    expect(screen.getAllByText('not_in_graph')).toHaveLength(1);
  });

  it("offers Pull requests only where project-git's pull-request is installed", async () => {
    Object.assign(service, {
      project: query({ project_id: 'p1', registered: true, project: null, repository: 'o/r' }),
      check: () => ({ fetch: () => Promise.resolve({ revision: 'r', count: 0, blocking: 0, dismissed: 0, documents: [] }) }),
    });
    scope.available = { routes: ['/spec-graph'], kits: ['spec-graph'], types: [] };
    const { unmount } = render(<SpecGraphScreen bridge={bridge()} />);
    await screen.findByText('nothing');
    expect(screen.queryByText('view_pulls')).toBeNull();
    expect(screen.getByText('view_graph')).toBeTruthy();
    unmount();

    scope.available = { routes: ['/spec-graph'], kits: ['spec-graph'], types: ['gts.cf.studio.domain.pull_request.v1~'] };
    render(<SpecGraphScreen bridge={bridge()} />);
    await screen.findByText('nothing');
    expect(screen.getByText('view_pulls')).toBeTruthy();
  });

  it('filters the findings by rule and gate from the bar above them', async () => {
    Object.assign(service, {
      project: query({ project_id: 'p1', registered: true, project: { repository: { ref: 'main' } } }),
      check: () => ({
        fetch: () =>
          Promise.resolve({
            revision: 'abc',
            count: 3,
            blocking: 2,
            dismissed: 0,
            documents: [
              { path: 'docs/a.md', detector: 'spec_graph', findings: [finding('f1', 'block', 'link.resolves'), { ...finding('f2', 'advise', 'contradiction.value'), source: 'llm:m@1' }] },
              { path: 'docs/b.md', detector: 'spec_graph', findings: [finding('f3', 'block', 'anchor.resolves')] },
            ],
          }),
      }),
    });
    render(<SpecGraphScreen bridge={bridge()} />);
    expect(await screen.findByText('anchor.resolves title')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: /^link\.resolves/ }));
    expect(screen.queryByText('anchor.resolves title')).toBeNull();          // another rule, and its document, leave
    expect(screen.queryByText('contradiction.value title')).toBeNull();
    expect(screen.getByText('link.resolves title')).toBeTruthy();
    fireEvent.click(screen.getByText('filter_all'));
    fireEvent.click(screen.getByRole('button', { name: 'gate_advise' }));
    expect(screen.getByText('contradiction.value title')).toBeTruthy();
    expect(screen.queryByText('link.resolves title')).toBeNull();
    fireEvent.click(screen.getByText('filter_all'));
    fireEvent.click(screen.getByRole('button', { name: /^found_by_rules/ }));
    expect(screen.queryByText('contradiction.value title')).toBeNull();
    expect(screen.getByText('link.resolves title')).toBeTruthy();
  });
});

