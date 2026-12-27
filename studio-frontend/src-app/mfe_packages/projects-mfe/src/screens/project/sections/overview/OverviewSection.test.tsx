import { act, fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { KIT_CONTENT_SHOWN_EVENT, type ShellTab } from '@constructor-studio/mfe-shared';
import type { ProjectStatus } from '../../../../model/projectStatus';

const { query, openScreen, phaseRead, phaseSet, available, live, nextSteps, deliveryRead, projectType } = vi.hoisted(() => ({
  projectType: { value: { type: null, config: null } as { type: unknown; config: unknown } },
  deliveryRead: vi.fn(),
  nextSteps: vi.fn((_props: Record<string, unknown>) => null),
  available: { value: null as unknown },
  live: { value: null as unknown },
  query: vi.fn(),
  openScreen: vi.fn(),
  phaseRead: vi.fn(),
  phaseSet: vi.fn(),
}));

vi.mock('../../../../i18n', () => ({
  useOverviewSectionTranslations: () => ({
    t: (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key),
    loading: false,
  }),
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  openScreen,
}));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: {
    getService: () => ({
      status: () => ({}),
      phase: () => ({ fetch: phaseRead }),
      setPhase: () => ({ fetch: phaseSet }),
      path: () => ({ fetch: deliveryRead }),
      nodes: () => ({}),
    }),
  },
  useApiQuery: query,
  useMfeBridge: () => null,
  // The shared path strip's own dictionary: its words as `path.<key>`.
  useScreenTranslations: () => ({ isLoaded: true }),
  useTranslation: () => ({ language: 'en', t: (key: string) => `path.${key.split(':').pop()}` }),
  useSharedProperty: (id: string) =>
    id.includes('screens.available') ? available.value : id.includes('last_event') ? live.value : null,
}));

// The type's next steps read their own data; NextSteps.test.tsx covers them.
vi.mock('./NextSteps', () => ({ NextSteps: nextSteps }));
// The project's type and config: what the header and About show.
vi.mock('./useProjectType', () => ({ useProjectType: () => projectType.value }));

import { OverviewSection } from './OverviewSection';

const blocked: ProjectStatus = {
  project_id: 'p1',
  verdict: 'blocked',
  label: 'Blocked',
  reason: 'last build failed',
  more: 1,
  signals: [
    {
      key: 'build',
      level: 'blocked',
      phrase: 'last build failed',
      detail: 'at abc1234',
      action: { label: 'Open Releases', target: 'releases' },
    },
    {
      key: 'nobody',
      level: 'risk',
      phrase: '2 pull requests with no reviewer',
      detail: null,
      action: { label: 'Show pull requests', target: 'pulls' },
    },
  ],
  path: [
    { step: 'repos', title: 'Connect a repository', state: 'done', flow: 'done', status: '1 repository, synced.', tab: 'sources', action: 'Open Sources' },
    { step: 'types', title: 'Type the documents', state: 'current', flow: 'current', status: '74 of 75 documents typed.', tab: 'specs', action: 'Open Specs' },
    { step: 'build', title: 'Build it', state: 'unknown', flow: 'later', status: 'CI runs not readable', tab: 'releases', action: 'Open Releases' },
  ],
  next: 'types',
  unread: ['builds', 'deployments'],
};

/** The project tabs the shell publishes (`AvailableScreens.tabs`), as the kits' manifests declare them. */
const tab = (route: string, kit: string | null, more: Partial<ShellTab> = {}): ShellTab => ({
  level: 'project',
  route,
  label: route,
  icon: null,
  placement: 'main',
  order: 10,
  kit,
  modelTab: route.split('/').filter(Boolean).pop() ?? route,
  entry: 'entry',
  ...more,
});
const TABS: ShellTab[] = [
  tab('/projects/overview', null),
  tab('/projects/sources', null),
  tab('/projects/specs', 'project-specs'),
  tab('/domain-model', 'project-domain-model', { modelTab: 'model' }),
  tab('/issues', 'project-domain-model', { holds: ['findings'] }),
  tab('/product', 'project-product', { modelTab: 'components' }),
  tab('/releases', 'delivery'),
  tab('/space', 'ide', { holds: ['ide', 'editor'] }),
];
/** What the shell publishes where every tab shows and the installed kits are not known yet. */
const EVERY_TAB = { routes: TABS.map((t) => t.route), kits: null, tabs: TABS };

const ok = (data: ProjectStatus) => ({ data, isLoading: false, isError: false, error: null, isFetching: false, refetch: vi.fn() });

describe('OverviewSection', () => {
  beforeEach(() => {
    available.value = EVERY_TAB;
    projectType.value = { type: null, config: null };
    nextSteps.mockImplementation(() => null);
    openScreen.mockReset();
    query.mockReturnValue(ok(blocked));
    phaseRead.mockReset();
    phaseSet.mockReset();
    deliveryRead.mockReset();
    deliveryRead.mockResolvedValue({ steps: [] });
    // Project lifecycle not installed: no phase anywhere.
    phaseRead.mockResolvedValue({ project_id: 'p1', installed: false, phase: null, phase_owner: null, phase_since: null, states: [], next: [] });
  });

  it("hands the next steps the organization whose model a project field is read from", () => {
    render(<OverviewSection projectId="p1" orgId="o1" />);
    expect(nextSteps).toHaveBeenCalled();
    expect(nextSteps.mock.lastCall?.[0]).toMatchObject({ projectId: 'p1', orgId: 'o1', path: blocked.path });
  });

  it('draws no phase of its own: Project lifecycle brings it, in the overview slot', () => {
    render(<OverviewSection projectId="p1" />);
    expect(phaseRead).not.toHaveBeenCalled();
    expect(document.querySelector('[data-project-phase]')).toBeNull();
  });

  it('shows the verdict, its reason and how many more', () => {
    render(<OverviewSection projectId="p1" />);
    expect(screen.getByText('Blocked').closest('[data-verdict]')?.getAttribute('data-verdict')).toBe('blocked');
    expect(screen.getAllByText('last build failed').length).toBeGreaterThan(0);
    expect(screen.getByText('more_below {"count":1}')).toBeTruthy();
  });

  it('makes the next step the primary action and opens its screen', () => {
    render(<OverviewSection projectId="p1" />);
    fireEvent.click(screen.getByRole('button', { name: 'Open Specs' }));
    expect(openScreen).toHaveBeenCalledWith(null, '/projects/specs');
    fireEvent.click(screen.getByRole('button', { name: 'open_ide' }));
    expect(openScreen).toHaveBeenLastCalledWith(null, '/space');
  });

  it('opens Open IDE as the primary action once the path is done', () => {
    query.mockReturnValue(ok({ ...blocked, next: null }));
    render(<OverviewSection projectId="p1" />);
    expect(screen.getAllByRole('button', { name: 'open_ide' })).toHaveLength(1);
  });

  it('shows Open IDE disabled, with the reason as its tooltip, where this browser may not open an IDE', () => {
    available.value = {
      tabs: TABS,
      routes: ['/projects/overview', '/projects/specs', '/space'],
      kits: null,
      refused: { '/space': 'construct_browser' },
    };
    render(<OverviewSection projectId="p1" />);
    const button = screen.getByRole('button', { name: 'open_ide' }) as HTMLButtonElement;
    expect(button.disabled).toBe(true);
    expect(button.title).toBe('open_ide_browser_required');
    // The reason is the button's tooltip (and its wrapper's: a disabled button takes no pointer), not a loose line.
    expect(document.querySelector('[data-ide-refused]')?.getAttribute('title')).toBe('open_ide_browser_required');
    expect(screen.queryByText('open_ide_browser_required')).toBeNull();
    fireEvent.click(button);
    expect(openScreen).not.toHaveBeenCalled();
  });

  it('keeps Open IDE enabled and says nothing where nothing is refused', () => {
    available.value = { tabs: TABS, routes: ['/projects/overview', '/projects/specs', '/space'], kits: null };
    render(<OverviewSection projectId="p1" />);
    expect((screen.getByRole('button', { name: 'open_ide' }) as HTMLButtonElement).disabled).toBe(false);
    expect(document.querySelector('[data-ide-refused]')).toBeNull();
  });

  it('lists the signals with an action only where this portal has the screen', () => {
    render(<OverviewSection projectId="p1" />);
    expect(document.querySelector('[data-attention="build"]')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Open Releases' }));
    expect(openScreen).toHaveBeenCalledWith(null, '/releases');
    // The pull request list is not in this portal: no dead button.
    expect(screen.queryByRole('button', { name: 'Show pull requests' })).toBeNull();
  });

  it("finds a signal's tab by its name in the model or a name its kit claims", () => {
    const findings: ProjectStatus = {
      ...blocked,
      signals: [
        { key: 'findings', level: 'risk', phrase: '3 open findings', detail: null, action: { label: 'Decide them', target: 'model' }, kit: 'project-domain-model' },
        { key: 'product', level: 'info', phrase: 'not composed', detail: null, action: { label: 'Compose it', target: 'components' }, kit: 'project-product' },
      ],
    };
    query.mockReturnValue(ok(findings));
    render(<OverviewSection projectId="p1" />);
    fireEvent.click(screen.getByRole('button', { name: 'Decide them' }));
    expect(openScreen).toHaveBeenLastCalledWith(null, '/issues');
    fireEvent.click(screen.getByRole('button', { name: 'Compose it' }));
    expect(openScreen).toHaveBeenLastCalledWith(null, '/product');
  });

  it('offers no button before the shell has published its tabs, and none to a tab it does not publish', () => {
    available.value = null;
    const { unmount } = render(<OverviewSection projectId="p1" />);
    expect(screen.queryByRole('button', { name: 'Open Releases' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'open_ide' })).toBeNull();
    unmount();
    // No kit brings a Releases tab here: the route alone opens nothing.
    available.value = { ...EVERY_TAB, tabs: TABS.filter((t) => t.route !== '/releases') };
    render(<OverviewSection projectId="p1" />);
    expect(screen.queryByRole('button', { name: 'Open Releases' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Open Specs' })).toBeTruthy();
  });

  it("offers no button to a kit's tab where that kit is not installed for the project", () => {
    // Releases (delivery) and Specs (project-specs) are not installed here.
    available.value = { tabs: TABS, routes: ['/projects/overview', '/projects/sources', '/space'], kits: [] };
    render(<OverviewSection projectId="p1" />);
    expect(screen.queryByRole('button', { name: 'Open Releases' })).toBeNull();
    // The next step's screen is missing too: Open IDE is the primary action.
    expect(document.querySelector('[data-next-step]')).toBeNull();
    expect(screen.getAllByRole('button', { name: 'open_ide' })).toHaveLength(1);
  });

  it('asks for the kit each signal and step names, not only for its route', () => {
    // The route shows, but the signal's kit is gone since the status was read.
    available.value = {
      tabs: TABS,
      routes: ['/projects/overview', '/projects/sources', '/projects/specs', '/releases', '/space'],
      kits: ['project-specs'],
    };
    const named: ProjectStatus = {
      ...blocked,
      signals: blocked.signals.map((s) => ({ ...s, kit: s.key === 'build' ? 'delivery' : 'project-git' })),
      path: blocked.path.map((p) => ({ ...p, kit: p.step === 'types' ? 'project-specs' : p.step === 'build' ? 'delivery' : null })),
      kits: ['project-specs'],
    };
    query.mockReturnValue(ok(named));
    render(<OverviewSection projectId="p1" />);
    expect(document.querySelector('[data-attention="build"]')).toBeTruthy();
    expect(screen.queryByRole('button', { name: 'Open Releases' })).toBeNull();
    // Specs is installed: its step stays the next one, with its button.
    expect(document.querySelector('[data-next-step]')).toBeTruthy();
  });

  it('reads the status again when a background run ends, not while one runs', async () => {
    vi.useFakeTimers();
    const refetch = vi.fn();
    query.mockReturnValue({ ...ok(blocked), refetch });
    live.value = null;
    const view = render(<OverviewSection projectId="p1" />);
    const run = (seq: number, state: string) => ({
      seq,
      at_ms: seq,
      kind: `task.${state}`,
      subject_type: 'task_run',
      subject_id: `r${seq}`,
      source: 'studio-tasks',
      payload: { run_id: `r${seq}`, state },
    });
    live.value = run(1, 'running');
    view.rerender(<OverviewSection projectId="p1" />);
    vi.advanceTimersByTime(1000);
    expect(refetch).not.toHaveBeenCalled();
    live.value = run(2, 'succeeded');
    view.rerender(<OverviewSection projectId="p1" />);
    vi.advanceTimersByTime(1000);
    expect(refetch).toHaveBeenCalledTimes(1);
    live.value = null;
    vi.useRealTimers();
  });

  it('keeps the status a minute instead of reading it on every tab click and refocus', () => {
    // The server reads every gear behind the status (studio-web#1077): with
    // `staleTime: 0` each visit to the tab, and each return to the window,
    // was such a read.
    render(<OverviewSection projectId="p1" />);
    expect(query).toHaveBeenCalledWith(expect.anything(), { staleTime: 60_000 });
  });

  it('reads the status again at once from Refresh, whatever its age', () => {
    const refetch = vi.fn();
    query.mockReturnValue({ ...ok(blocked), refetch });
    render(<OverviewSection projectId="p1" />);
    fireEvent.click(screen.getByRole('button', { name: 'refresh' }));
    expect(refetch).toHaveBeenCalledTimes(1);
  });

  it('names the sources it could not read', () => {
    render(<OverviewSection projectId="p1" />);
    expect(screen.getByText('not_read {"sources":"builds, deployments"}')).toBeTruthy();
  });

  it('draws no path of its own: the Git kit brings it, in the overview slot', () => {
    query.mockReturnValue(ok({ ...blocked, stages: [{ id: 'sources', number: 1, state: 'done', cause: '', tab: 'sources', focus: true }] }));
    render(<OverviewSection projectId="p1" />);
    expect(document.querySelector('[data-stage]')).toBeNull();
    expect(deliveryRead).not.toHaveBeenCalled();
  });

  it('shows a minimal Studio (no kit draws a path) its verdict alone, with Open IDE', () => {
    query.mockReturnValue(
      ok({
        ...blocked,
        verdict: 'on_track',
        label: 'On track',
        reason: 'nothing needs attention',
        more: 0,
        signals: [],
        path: [],
        stages: [],
        next: null,
        unread: [],
      }),
    );
    render(<OverviewSection projectId="p1" />);
    expect(screen.getByText('nothing needs attention')).toBeTruthy();
    expect(screen.queryByText(/path/i)).toBeNull();
    expect(document.querySelector('[data-stage]')).toBeNull();
    expect(document.querySelector('[data-next-step]')).toBeNull();
    expect(screen.getAllByRole('button', { name: 'open_ide' })).toHaveLength(1);
    expect(screen.getByText('nothing_waits')).toBeTruthy();
  });

  it('shows a 503 as studio-mcp being down, not as an empty project', () => {
    query.mockReturnValue({
      data: undefined,
      isLoading: false,
      isError: true,
      error: Object.assign(new Error('Service Unavailable'), { response: { status: 503 } }),
      isFetching: false,
      refetch: vi.fn(),
    });
    render(<OverviewSection projectId="p1" />);
    expect(screen.getByRole('alert').textContent).toContain('status_unavailable');
    expect(screen.queryByText('nothing_waits')).toBeNull();
  });

  it('says plainly when nothing waits', () => {
    query.mockReturnValue(ok({ ...blocked, verdict: 'on_track', label: 'On track', signals: [], unread: [], more: 0 }));
    render(<OverviewSection projectId="p1" />);
    expect(screen.getByText('nothing_waits')).toBeTruthy();
  });

  describe('laid out like a repository home page', () => {
    /** The host says how many contributions show at the Repositories anchor. */
    const reposShown = (count: number) =>
      act(() => {
        document
          .querySelector('[data-kit-content-anchor="project.overview.repositories"]')
          ?.dispatchEvent(new CustomEvent(KIT_CONTENT_SHOWN_EVENT, { detail: { count } }));
      });

    const placeOf = (node: Element) =>
      node.getAttribute('data-kit-content-anchor') ??
      (node.hasAttribute('data-project-todo')
        ? 'todo'
        : node.hasAttribute('data-overview-about')
          ? 'about'
          : node.hasAttribute('data-overview-repositories')
            ? 'repos'
            : '?');

    it('puts the lead slot, What to do now and the content slot in the main column, in that order', () => {
      render(<OverviewSection projectId="p1" />);
      const main = document.querySelector('[data-overview-main]');
      expect([...(main?.querySelectorAll('[data-kit-content-anchor], [data-project-todo]') ?? [])].map(placeOf)).toEqual([
        'project.overview.lead',
        'todo',
        'project.overview.content',
      ]);
    });

    it("gives the kits' side slot the sidebar, after About and Repositories' anchor", () => {
      render(<OverviewSection projectId="p1" />);
      const side = screen.getByRole('complementary', { name: 'sidebar_label' });
      const order = [
        ...side.querySelectorAll('[data-overview-about], [data-overview-repositories], [data-kit-content-anchor]'),
      ].map(placeOf);
      expect(order).toEqual(['about', 'project.overview.repositories', 'project.overview.side']);
      // Repositories is a kit's to fill; the frame draws its own only where none does.
      expect(side.querySelector('[data-overview-repositories]')).toBeNull();
      reposShown(0);
      expect(
        [...side.querySelectorAll('[data-overview-about], [data-overview-repositories], [data-kit-content-anchor]')].map(placeOf)
      ).toEqual(['about', 'project.overview.repositories', 'repos', 'project.overview.side']);
      expect(document.querySelector('[data-overview-main] [data-kit-content-anchor="project.overview.side"]')).toBeNull();
    });

    it('merges what needs attention and the next steps into one card, attention first', () => {
      nextSteps.mockImplementation(() => <div data-next-steps="gears-project" /> as never);
      render(<OverviewSection projectId="p1" />);
      const todo = document.querySelector('[data-project-todo]');
      const groups = [...(todo?.querySelectorAll('[data-project-needs], [data-next-steps]') ?? [])];
      expect(groups.map((g) => (g.hasAttribute('data-project-needs') ? 'needs' : 'next'))).toEqual(['needs', 'next']);
      expect(todo?.querySelector('[data-attention="build"]')).toBeTruthy();
      expect(screen.getByRole('heading', { name: 'todo_title' })).toBeTruthy();
    });

    it('heads the screen with the project, its type and its verdict', () => {
      projectType.value = { type: { slug: 'gears-project', name: 'Gears project', description: '' }, config: null };
      render(<OverviewSection projectId="p1" projectName="Fleet" />);
      const head = document.querySelector('[data-overview-head]');
      expect(head?.textContent).toContain('Fleet');
      expect(head?.querySelector('[data-project-type]')?.textContent).toBe('Gears project');
      expect(head?.querySelector('[data-verdict]')).toBeTruthy();
      expect(head?.querySelector('[data-next-step]')).toBeTruthy();
    });

    it('shows when the status was computed in the header, with its own recompute instead of a second refresh', () => {
      query.mockReturnValue(ok({ ...blocked, computed_at: new Date(Date.now() - 9 * 60_000).toISOString() }));
      render(<OverviewSection projectId="p1" />);
      const computed = document.querySelector('[data-overview-head] [data-status-computed]');
      expect(computed?.textContent).toContain('status_computed');
      expect(screen.queryByRole('button', { name: 'refresh' })).toBeNull();
      expect(screen.getByRole('button', { name: 'status_refresh' })).toBeTruthy();
    });

    it("tells About the project's type, brief and creation, and lists its repositories with their branch", () => {
      projectType.value = {
        type: { slug: 'gears-project', name: 'Gears project', description: '' },
        config: {
          brief: 'Tea for the fleet',
          sources: [{ connection_id: 'c1', full_path: 'acme/fleet', clone_url: 'https://x/acme/fleet.git', branch: 'main' }],
        },
      };
      available.value = { tabs: TABS, routes: ['/projects/overview', '/projects/sources'], kits: null };
      render(<OverviewSection projectId="p1" createdAt="2026-11-02T10:00:00Z" />);
      reposShown(0);
      const about = document.querySelector('[data-overview-about]');
      expect(about?.textContent).toContain('Tea for the fleet');
      expect(about?.querySelector('[data-about-type]')?.textContent).toBe('Gears project');
      expect(about?.querySelector('[data-about-created]')?.textContent).not.toBe('');
      const repo = document.querySelector('[data-repo="acme/fleet"]');
      expect(repo?.textContent).toContain('main');
      // What is known of a repository's sync is a kit's: the frame's own list says none.
      expect(repo?.querySelector('[data-repo-sync]')).toBeNull();
      fireEvent.click(screen.getByRole('button', { name: 'repos_open' }));
      expect(openScreen).toHaveBeenCalledWith(null, '/projects/sources');
    });

    it('draws nothing of its own for Repositories where a kit fills it', () => {
      render(<OverviewSection projectId="p1" />);
      reposShown(1);
      expect(document.querySelector('[data-overview-repositories]')).toBeNull();
    });

    it('says a project has no repositories, and offers no Sources link where the tab is missing', () => {
      available.value = { tabs: TABS, routes: ['/projects/overview'], kits: null };
      render(<OverviewSection projectId="p1" />);
      reposShown(0);
      expect(document.querySelector('[data-repos-empty]')).toBeTruthy();
      expect(screen.queryByRole('button', { name: 'repos_open' })).toBeNull();
    });
  });
});
