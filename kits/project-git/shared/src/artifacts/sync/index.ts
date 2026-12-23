/**
 * A project's import into the artifact graph (studio-artifact-ingest, the
 * `project-git` kit's gear), as one module every realm that shows it
 * registers: the project frame (Overview's first import, Sources) and the
 * Artifacts tab, wherever each is drawn. Its own entry,
 * `@constructor-studio/project-git-shared/artifacts/sync`.
 *
 * - `artifactSyncSlice` and `initArtifactSyncEffects(dispatch, app, scope)`:
 *   `registerSlice(artifactSyncSlice, (dispatch) => initArtifactSyncEffects(dispatch, app, scope))`
 *   in the realm's `init.ts`. The store and the eventBus are the realm's, so
 *   each realm follows the syncs it asked for, and on opening a project picks
 *   up the gear's syncs in flight for it (studio-tasks runs), whichever realm
 *   asked.
 * - `scope` (`ProjectScopeSource` from the main entry): the project the realm
 *   has open and its organization.
 * - `useArtifactImport`, `useProjectImport`, `cancelRepoSync`,
 *   `retryRepoSync`: what a screen reads and asks.
 * - The model: which sources a sync can be asked for (`syncPlan`,
 *   `unsyncedSources`, `repoNodeOf`), a run's line (`repoImport`), and the
 *   tab's session records of what it asked (`importAttempts`).
 * - Its words: why a sync did not come through, the `artifacts_reason_*`
 *   keys it gives a `Refusal`, in its own dictionary (`i18n/`), so a realm
 *   that shows a reason needs no copy. `useSyncTranslations()` once in the
 *   realm's root; `useSyncText` and `syncReasonText` where a reason shows.
 */

export {
  ARTIFACT_SYNC_SLICE_KEY,
  artifactSyncSlice,
  importAbandoned,
  importLookedUp,
  importResumed,
  importStarted,
  lookupStarted,
  projectImport,
  repoCancelling,
  repoControlRefused,
  repoEnqueued,
  repoProgressed,
  repoRetried,
  repoUpdated,
  reposAdded,
  type ArtifactSyncState,
  type ImportPhase,
  type ProjectImport,
  type RepoImport,
} from './syncSlice';
export { initArtifactSyncEffects } from './syncEffects';
export type { RepoRef, RepoRefusal, SyncRepo, SyncRequest } from './syncEvents';
export {
  INGEST_TASK_TYPE,
  canCancel,
  canRetry,
  inFlight,
  projectRuns,
  repoStatusOf,
  type RepoImportStatus,
  type ResumedRun,
} from './repoImport';
export {
  SYNCABLE_PROVIDERS,
  pathKey,
  repoNodeOf,
  syncPlan,
  unsyncedSources,
  type SyncPlan,
} from './syncRequest';
export { attemptedInTab, recordAttempt, recordRequests, requestedInTab } from './importAttempts';
export {
  cancelRepoSync,
  retryRepoSync,
  useArtifactImport,
  useProjectImport,
  type ArtifactImportView,
} from './useArtifactImport';
export { syncReasonText, useSyncText, useSyncTranslations } from './syncText';
