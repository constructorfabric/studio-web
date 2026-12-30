// @vitest-environment node
import { describe, expect, it, vi } from 'vitest';
import type { AppDispatch, FrontXApp } from '@gears-frontx/react';
import { createProjectScope } from '@constructor-studio/mfe-shared';
import reducer, { specsProjectOpened, type SpecsScopeState } from '../slices/specsScopeSlice';
import { initSpecsScopeEffects } from './specsScopeEffects';

/** A store of the scope slice alone, and the actions it was sent. */
function store() {
  let state: SpecsScopeState = reducer(undefined, { type: '@@init' });
  const sent: unknown[] = [];
  const dispatch = vi.fn((action: Parameters<typeof reducer>[1]) => {
    sent.push(action);
    state = reducer(state, action);
    return action;
  }) as unknown as AppDispatch;
  const app = { store: { getState: () => ({ 'projects/specsScope': state }) } } as unknown as FrontXApp;
  return { dispatch, app, sent, state: () => state };
}

describe("Specs' scope, followed into the store", () => {
  it('starts the Specs slices over when the root opens another project, and only then', () => {
    const scope = createProjectScope();
    const { dispatch, app, sent, state } = store();
    initSpecsScopeEffects(dispatch, app, scope);
    expect(sent).toEqual([]);

    scope.set({ projectId: 'p-1', organizationId: 'org-1' });
    expect(sent).toEqual([specsProjectOpened('p-1')]);
    expect(state().projectId).toBe('p-1');

    // Another organization for the same project starts nothing over.
    scope.set({ projectId: 'p-1', organizationId: 'org-2' });
    expect(sent).toHaveLength(1);

    scope.set({ projectId: 'p-2', organizationId: 'org-2' });
    scope.set({ projectId: null, organizationId: 'org-2' });
    expect(sent).toEqual([specsProjectOpened('p-1'), specsProjectOpened('p-2'), specsProjectOpened(null)]);
  });

  it('takes a project the scope had before it started', () => {
    const scope = createProjectScope({ projectId: 'p-1', organizationId: null });
    const { dispatch, app, sent } = store();
    initSpecsScopeEffects(dispatch, app, scope);
    expect(sent).toEqual([specsProjectOpened('p-1')]);
  });
});
