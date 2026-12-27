import { renderHook } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { FrontXApp } from '@gears-frontx/react';
import type { ConnectionDto } from '@constructor-studio/mfe-shared';

/** What the row menu's items do (DoD `...-sources-menu-sync`). */

const { connections, emit, bridge, openScreen, detachView, shareView } = vi.hoisted(() => ({
  connections: { current: { connections: [] as ConnectionDto[], loading: false, failed: false } },
  emit: vi.fn(),
  bridge: { id: 'bridge' },
  openScreen: vi.fn(),
  detachView: { detach: () => undefined, detaching: new Set<string>() },
  shareView: { saves: {}, save: vi.fn() },
}));

const queryCache = { invalidate: vi.fn(), set: vi.fn() };
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useQueryCache: () => queryCache,
  eventBus: { emit },
  useMfeBridge: () => bridge,
}));
// One answer per state of the connections, as the hook's own memo gives.
const views = new WeakMap<object, object>();
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useSourceConnections: () => {
    if (!views.has(connections.current)) {
      views.set(connections.current, {
        ...connections.current,
        byId: new Map(connections.current.connections.map((entry) => [entry.id, entry])),
        providerName: (p: string) => `name:${p}`,
      });
    }
    return views.get(connections.current);
  },
  openScreen,
}));
vi.mock('./useShareSaves', () => ({
  useShareSaves: () => shareView,
}));
vi.mock('./useSourceDetach', () => ({
  useSourceDetach: () => detachView,
}));

import { sourceRow } from '../model/sourceRows.fixture';
import { useSourceRowActions } from './useSourceRowActions';

const connection = (id: string, provider: string): ConnectionDto =>
  ({ id, provider, label: id, base_url: '', secret_ref: `studio-connection-${id}` }) as ConnectionDto;

const ROW = sourceRow();
const APP = {} as FrontXApp;

const render = () => renderHook(() => useSourceRowActions('p-1', 'ws-1', 'org-1', APP)).result.current;

beforeEach(() => {
  vi.clearAllMocks();
  connections.current = {
    connections: [connection('c-github', 'github'), connection('c-gitlab', 'gitlab')],
    loading: false,
    failed: false,
  };
});

describe('Sync now', () => {
  it("adds the one repository to the project's import", () => {
    render().syncNow(ROW, false);
    expect(emit).toHaveBeenCalledTimes(1);
    expect(emit).toHaveBeenCalledWith('mfe/artifacts/repos-added', {
      projectId: 'p-1',
      workspaceId: 'ws-1',
      repos: [
        {
          repo: 'acme/api',
          provider: 'github',
          baseUrl: undefined,
          secretRef: 'studio-connection-c-github',
        },
      ],
      unsyncable: [],
    });
  });

  it('retries the stopped run instead of asking for another', () => {
    render().syncNow(ROW, true);
    expect(emit).toHaveBeenCalledTimes(1);
    expect(emit).toHaveBeenCalledWith('mfe/artifacts/retry-requested', {
      projectId: 'p-1',
      repo: 'acme/api',
    });
  });
});

it('Cancel sync asks the import to stop the run', () => {
  render().cancelSync(ROW);
  expect(emit).toHaveBeenCalledWith('mfe/artifacts/cancel-requested', {
    projectId: 'p-1',
    repo: 'acme/api',
  });
});

it("Changes saves the row's share mode, and nothing when it is unchanged", () => {
  render().changeShareMode(ROW, 'pull_request');
  expect(shareView.save).toHaveBeenCalledWith(
    'c-github:acme/api',
    { connection_id: 'c-github', full_path: 'acme/api' },
    'pull_request'
  );
  shareView.save.mockClear();
  render().changeShareMode(ROW, 'branch');
  expect(shareView.save).not.toHaveBeenCalled();
});

it('gives the saves of the share mode as they are', () => {
  expect(render().shareSaves).toBe(shareView.saves);
});

it("Open the sync's run asks the shell for Background work at that run", () => {
  render().openSyncRun('run-7');
  expect(openScreen).toHaveBeenCalledWith(bridge, '/organization/tasks', 'run-run-7');
});

it('says whether the connections were read', () => {
  expect(render().connectionsRead).toBe(true);
  connections.current = { ...connections.current, failed: true };
  expect(render().connectionsRead).toBe(false);
  connections.current = { ...connections.current, failed: false, loading: true };
  expect(render().connectionsRead).toBe(false);
});

it('gives the same actions on every render while nothing they use changes', () => {
  const hook = renderHook(() => useSourceRowActions('p-1', 'ws-1', 'org-1', APP));
  const first = hook.result.current;

  hook.rerender();
  expect(hook.result.current).toBe(first);
});
