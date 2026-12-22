import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, render, screen } from '@testing-library/react';
import type { SlotFailure } from '@/app/mfe/slotMounts';

const { state, reconcile, failures } = vi.hoisted(() => {
  const listeners = new Set<() => void>();
  let list: SlotFailure[] = [];
  return {
    state: {
      registered: [] as Array<{ id: string; domain: string; entry: string; presentation: Record<string, unknown> }>,
      installed: null as ReadonlySet<string> | null,
      running: null as ReadonlySet<string> | null,
      runningAsked: [] as boolean[],
      level: 'project' as string,
      screenRoute: '/projects/overview' as string | null,
      domains: true,
      language: 'en',
    },
    reconcile: vi.fn(),
    failures: {
      get: () => list,
      set(next: SlotFailure[]) {
        list = next;
        for (const l of listeners) l();
      },
      subscribe(l: () => void) {
        listeners.add(l);
        return () => listeners.delete(l);
      },
    },
  };
});

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useFrontX: () => ({ mfeRegistry: { getDomain: (id: string) => (state.domains ? { id } : undefined) } }),
  useAppSelector: () => 'ready',
  useDomainExtensions: () => state.registered,
  ExtensionDomainSlot: ({ domainId, onAttached }: { domainId: string; onAttached?: (root: Element) => void }) => (
    <div data-domain-id={domainId} ref={(el) => { if (el) onAttached?.(el); }} />
  ),
}));
vi.mock('@/app/mfe/slotMounts', () => ({
  slotMountsOf: () => ({ reconcile, failures: failures.get, subscribe: failures.subscribe }),
}));
vi.mock('@/app/mfe/runtimeKits', () => ({
  runtimeKitsOf: () => ({ subscribe: () => () => undefined, revision: () => 0 }),
}));
vi.mock('./useInstalledKits', () => ({ useInstalledKits: () => state.installed }));
vi.mock('./useOrganizationVendor', () => ({
  useKitsRunningHere: (enabled: boolean) => {
    state.runningAsked.push(enabled);
    return enabled ? state.running : null;
  },
}));
vi.mock('./useScreenLevel', () => ({ useScreenLevel: () => state.level }));
vi.mock('./useScreenRoute', () => ({ useScreenRoute: () => state.screenRoute }));
vi.mock('@/app/i18n/shellTranslations', () => ({
  useShellText: () =>
    Object.assign((key: string, params?: Record<string, string>) => (params ? `${key}:${Object.values(params).join(',')}` : key), {
      language: state.language,
    }),
}));

import { KitSlot, ProjectStatusSlot } from './KitSlot';
import { SHELL_SLOTS } from '@/app/mfe/slots';

const panel = (name: string, presentation: Record<string, unknown> = {}) => ({
  id: `ext.${name}`,
  domain: SHELL_SLOTS.screenPanels.domainId,
  entry: 'entry',
  presentation: { label: name, ...presentation },
});

describe('KitSlot', () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    failures.set([]);
    state.registered = [];
    state.installed = null;
    state.running = null;
    state.runningAsked = [];
    state.level = 'project';
    state.screenRoute = '/projects/overview';
    state.domains = true;
    state.language = 'en';
  });

  it('draws nothing before the shell has registered its slot domains', () => {
    state.domains = false;
    const { container } = render(<KitSlot slot={SHELL_SLOTS.screenPanels} />);
    expect(container.innerHTML).toBe('');
    expect(reconcile).not.toHaveBeenCalled();
  });

  it('mounts, in order, the contributions that show here once its root is attached', () => {
    state.registered = [
      panel('later', { order: 20 }),
      panel('elsewhere', { screen: '/projects/artifacts' }),
      panel('first', { order: 10, kit: 'alpha' }),
    ];
    render(<KitSlot slot={SHELL_SLOTS.screenPanels} direction="column" />);
    expect(reconcile).toHaveBeenCalledTimes(1);
    expect(reconcile.mock.calls[0][0].map((ext: { id: string }) => ext.id)).toEqual(['ext.first', 'ext.later']);
  });

  it('leaves out a kit’s contribution where the kit is not installed, and draws nothing when nothing shows', () => {
    state.installed = new Set(['beta']);
    state.registered = [panel('alpha', { kit: 'alpha' })];
    const { container } = render(<KitSlot slot={SHELL_SLOTS.screenPanels} />);
    expect(reconcile.mock.calls[0][0]).toEqual([]);
    expect(container.querySelector('[data-kit-slot]')?.className).toContain('hidden');
  });

  it('shows a contribution that reaches every organization wherever the deployment runs its kit, installed here or not', () => {
    state.installed = new Set(['beta']);
    state.running = new Set(['alpha', 'beta']);
    state.registered = [panel('answer', { kit: 'alpha', everyOrganization: true }), panel('own', { kit: 'alpha' })];
    render(<KitSlot slot={SHELL_SLOTS.screenPanels} />);
    expect(reconcile.mock.calls[0][0].map((ext: { id: string }) => ext.id)).toEqual(['ext.answer']);
    expect(state.runningAsked.every(Boolean)).toBe(true);
  });

  it('leaves it out where the deployment does not run its kit, and while that is unknown', () => {
    state.installed = new Set(['beta']);
    state.registered = [panel('answer', { kit: 'alpha', everyOrganization: true })];
    const view = render(<KitSlot slot={SHELL_SLOTS.screenPanels} />);
    expect(reconcile.mock.lastCall?.[0]).toEqual([]);
    state.running = new Set(['beta']);
    view.rerender(<KitSlot slot={SHELL_SLOTS.screenPanels} />);
    expect(reconcile.mock.lastCall?.[0]).toEqual([]);
  });

  it('does not ask what the deployment runs while no contribution reaches every organization', () => {
    state.registered = [panel('own', { kit: 'alpha' })];
    render(<KitSlot slot={SHELL_SLOTS.screenPanels} />);
    expect(state.runningAsked.length).toBeGreaterThan(0);
    expect(state.runningAsked.some(Boolean)).toBe(false);
  });

  it('tells how many contributions show here, each time that changes', () => {
    const onShown = vi.fn();
    state.installed = new Set(['beta']);
    state.registered = [panel('alpha', { kit: 'alpha' })];
    const view = render(<KitSlot slot={SHELL_SLOTS.screenPanels} insideScreen onShown={onShown} />);
    expect(onShown).toHaveBeenLastCalledWith(0);
    state.installed = new Set(['alpha']);
    view.rerender(<KitSlot slot={SHELL_SLOTS.screenPanels} insideScreen onShown={onShown} />);
    expect(onShown).toHaveBeenLastCalledWith(1);
    expect(onShown).toHaveBeenCalledTimes(2);
  });

  it('names a contribution that did not come up, beside the others', () => {
    state.registered = [panel('broken'), panel('fine')];
    render(<KitSlot slot={SHELL_SLOTS.screenPanels} />);
    act(() => failures.set([{ id: 'ext.broken', label: 'broken', reason: 'chunk 404' }]));
    const note = screen.getByRole('status');
    expect(note.textContent).toBe('kit_slot_failed:broken');
    expect(note.getAttribute('title')).toBe('chunk 404');
  });

  it("names a contribution that did not come up in the person's language, where its kit brings the word", () => {
    state.language = 'ru';
    state.registered = [panel('Project phase', { labels: { ru: 'Фаза проекта' } }), panel('Recent activity')];
    render(<KitSlot slot={SHELL_SLOTS.screenPanels} />);
    act(() =>
      failures.set([
        { id: 'ext.Project phase', label: 'Project phase', labels: { ru: 'Фаза проекта' }, reason: 'chunk 404' },
        { id: 'ext.Recent activity', label: 'Recent activity', reason: 'chunk 404' },
      ])
    );
    expect(screen.getAllByRole('status').map((note) => note.textContent)).toEqual([
      'kit_slot_failed:Фаза проекта',
      'kit_slot_failed:Recent activity',
    ]);
  });

  it('draws the project status slot only while a project is open', () => {
    state.level = 'workspace';
    const { container, rerender } = render(<ProjectStatusSlot />);
    expect(container.querySelector('[data-kit-slot]')).toBeNull();
    state.level = 'project';
    rerender(<ProjectStatusSlot />);
    expect(container.querySelector('[data-kit-slot="project.header.status"]')).not.toBeNull();
  });
});
