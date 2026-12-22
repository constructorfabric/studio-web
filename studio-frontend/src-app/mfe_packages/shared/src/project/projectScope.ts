/**
 * What a realm has open: a project, and the organization it is filed under.
 * The client engines that follow a project (the artifact sync, the document
 * upload) read it through this instead of one screen's navigation state, so
 * every realm that hosts a project tab runs them on its own scope.
 */

import type { FrontXApp } from '@gears-frontx/react';

export interface ProjectScope {
  /** The project open in the realm; null when none is. */
  projectId: string | null;
  /**
   * The organization the project is filed under, which for a platform
   * administrator is not home; null until the realm knows it.
   */
  organizationId: string | null;
}

export interface ProjectScopeSource {
  /** The scope now. */
  get: () => ProjectScope;
  /**
   * Calls `listener` whenever the scope may have changed, and returns the
   * unsubscribe. Without it, the realm's store: right for a realm that keeps
   * its scope there, as the project frame does in its nav slice.
   */
  subscribe?: (listener: () => void) => () => void;
}

/** A scope's change notifications: its own, or the realm's store's. */
export function scopeSubscription(
  scope: ProjectScopeSource,
  app: FrontXApp
): (listener: () => void) => () => void {
  return scope.subscribe ?? ((listener) => app.store.subscribe(listener));
}

export const NO_PROJECT_SCOPE: ProjectScope = { projectId: null, organizationId: null };

export interface ProjectScopeHolder extends Required<ProjectScopeSource> {
  /** Says the realm has `next` open; listeners hear of a change only. */
  set: (next: ProjectScope) => void;
}

/**
 * A scope kept outside the store, for a realm that learns its project from the
 * host (`STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT`) in its root: `init.ts`
 * passes the holder to the engines, the root calls `set`.
 */
export function createProjectScope(initial: ProjectScope = NO_PROJECT_SCOPE): ProjectScopeHolder {
  let current = initial;
  const listeners = new Set<() => void>();
  return {
    get: () => current,
    set: (next) => {
      if (next.projectId === current.projectId && next.organizationId === current.organizationId) return;
      current = { projectId: next.projectId, organizationId: next.organizationId };
      for (const listener of [...listeners]) listener();
    },
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}
