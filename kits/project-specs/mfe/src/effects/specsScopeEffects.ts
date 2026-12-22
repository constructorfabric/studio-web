/**
 * Follows the realm's project scope into the store: when `scope` says another
 * project is open, the Specs slices start over (`specsProjectOpened`), as
 * they did on the project frame's `openProject`.
 */

import type { AppDispatch, FrontXApp, RootState } from '@gears-frontx/react';
import type { ProjectScopeSource } from '@constructor-studio/mfe-shared';
import { SPECS_SCOPE_SLICE_KEY, specsProjectOpened } from '../slices/specsScopeSlice';

export function initSpecsScopeEffects(
  dispatch: AppDispatch,
  app: FrontXApp,
  scope: ProjectScopeSource
): void {
  const opened = (): void => {
    const { projectId } = scope.get();
    if ((app.store.getState() as RootState)[SPECS_SCOPE_SLICE_KEY].projectId !== projectId) {
      dispatch(specsProjectOpened(projectId));
    }
  };
  // Without its own notifications, a scope changes with the store (mfe-shared's `ProjectScopeSource`).
  (scope.subscribe ?? ((listener: () => void) => app.store.subscribe(listener)))(opened);
  opened();
}
