import { renderHook } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

/** Only source-code drivers reach the picker (algo `...-project-create-repos`, `inst-1`). */

const { providers, connections, connectionsRead } = vi.hoisted(() => ({
  providers: {
    items: [
      { provider: 'github', display_name: 'GitHub', category: 'source_code' },
      { provider: 'gitea', display_name: 'Gitea', category: 'source_code', icon: '<svg/>' },
      { provider: 'openai', display_name: 'OpenAI', category: 'model' },
    ],
  },
  connections: {
    items: [
      { id: 'c-github', provider: 'github', label: 'acme' },
      { id: 'c-openai', provider: 'openai', label: 'llm' },
    ],
  },
  /** The connections read, by its parameters. */
  connectionsRead: vi.fn((_params: unknown) => 'connections'),
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: {
    getService: () => ({ providers: 'providers', connections: connectionsRead }),
  },
  useApiQuery: (read: string) => ({
    data: read === 'providers' ? providers : connections,
    isLoading: false,
    isError: false,
  }),
}));

import { useSourceConnections } from './useSourceConnections';

beforeEach(() => {
  connectionsRead.mockClear();
});

describe('the source connections', () => {
  it("are the organization's alone, and a project's own with everything above it (#1043)", () => {
    renderHook(() => useSourceConnections('org-1'));
    expect(connectionsRead).toHaveBeenLastCalledWith({ tenantId: 'org-1' });

    renderHook(() => useSourceConnections('org-1', 'p-1'));
    expect(connectionsRead).toHaveBeenLastCalledWith({ tenantId: 'p-1', withAncestors: true });
  });

  it('leave out a provider that is not a source-code driver, and its connections', () => {
    const { result } = renderHook(() => useSourceConnections('org-1'));

    expect(result.current.providers.map((entry) => entry.provider)).toEqual(['github', 'gitea']);
    expect(result.current.connections.map((entry) => entry.id)).toEqual(['c-github']);
  });

  it("keep the mark a provider's driver brings, and none for one that brings none (ADR-0079)", () => {
    const { result } = renderHook(() => useSourceConnections('org-1'));

    expect(result.current.providers.map((entry) => entry.icon)).toEqual([null, '<svg/>']);
  });

  it('are given by id as well, for a sync request', () => {
    const { result } = renderHook(() => useSourceConnections('org-1'));

    expect([...result.current.byId.keys()]).toEqual(['c-github']);
    expect(result.current.byId.get('c-github')?.label).toBe('acme');
  });

  it('keep the same list and map while the answers stay the same', () => {
    const { result, rerender } = renderHook(() => useSourceConnections('org-1'));
    const { connections: list, byId } = result.current;

    rerender();

    expect(result.current.connections).toBe(list);
    expect(result.current.byId).toBe(byId);
  });
});
