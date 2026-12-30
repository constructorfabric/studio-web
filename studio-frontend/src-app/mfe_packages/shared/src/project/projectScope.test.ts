// @vitest-environment node
import { describe, expect, it, vi } from 'vitest';
import type { FrontXApp } from '@gears-frontx/react';
import { createProjectScope, scopeSubscription } from './projectScope';

describe('a scope held outside the store', () => {
  it('tells its listeners of a change, and only of a change', () => {
    const scope = createProjectScope();
    const listener = vi.fn();
    const stop = scope.subscribe(listener);

    scope.set({ projectId: 'p-1', organizationId: null });
    scope.set({ projectId: 'p-1', organizationId: null });
    expect(listener).toHaveBeenCalledTimes(1);
    expect(scope.get()).toEqual({ projectId: 'p-1', organizationId: null });

    scope.set({ projectId: 'p-1', organizationId: 'o-1' });
    expect(listener).toHaveBeenCalledTimes(2);

    stop();
    scope.set({ projectId: null, organizationId: null });
    expect(listener).toHaveBeenCalledTimes(2);
  });
});

describe("a scope's change notifications", () => {
  it("are the realm's store's when the scope has none of its own", () => {
    const unsubscribe = vi.fn();
    const subscribe = vi.fn(() => unsubscribe);
    const app = { store: { subscribe } } as unknown as FrontXApp;
    const listener = vi.fn();

    const stop = scopeSubscription({ get: () => ({ projectId: null, organizationId: null }) }, app)(listener);

    expect(subscribe).toHaveBeenCalledWith(listener);
    stop();
    expect(unsubscribe).toHaveBeenCalled();
  });
});
