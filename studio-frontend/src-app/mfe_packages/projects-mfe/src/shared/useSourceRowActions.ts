// @cpt-flow:cpt-studiofrontend-flow-project-sources-row-menu:p1
// @cpt-flow:cpt-studiofrontend-flow-project-specs-from-source:p1
// @cpt-dod:cpt-studiofrontend-dod-project-sources-menu-sync:p1
// @cpt-dod:cpt-studiofrontend-dod-project-sources-menu-specs:p1
import { useCallback, useMemo } from 'react';
import { apiRegistry, eventBus, useMfeBridge, useQueryCache } from '@gears-frontx/react';
import {
  AccountsApiService,
  PROJECT_CONFIG_TYPE,
  handOffSource,
  openScreen,
  useSourceConnections,
  type ProjectConfig,
} from '@constructor-studio/mfe-shared';
import { useLandingRoute } from './useLandingRoute';
import { withBranch, type ShareMode } from '../model/projectSources';
import type { SourceRow } from '../model/sourceRows';
import { syncRunView } from '../model/sourceSyncRun';
import { cancelRepoSync, retryRepoSync, syncPlan } from '@constructor-studio/mfe-shared/artifacts/sync';
import { useSourceDetach } from './useSourceDetach';
import { projectConfigQuery } from '@constructor-studio/mfe-shared';
import '../events/sourcesConnectEvents';

export interface SourceRowActions {
  connectionsRead: boolean;
  providerName: (provider: string) => string;
  syncNow: (row: SourceRow, retry: boolean) => void;
  cancelSync: (row: SourceRow) => void;
  /**
   * Open the tab that shows what came out of the row's source: the one whose
   * kit claims the `source` moment (`presentation.landing`), handed the
   * source through the shared query cache. Null when none shows here.
   */
  openSpecs: ((row: SourceRow) => void) | null;
  /**
   * Open the tab where the project's uploaded documents are listed: the one
   * whose kit claims them (`presentation.landing`). Null when none shows here.
   */
  openUploads: (() => void) | null;
  /** Write how "Share with the team" lands edits in the row's repository. */
  changeShareMode: (row: SourceRow, mode: ShareMode) => void;
  /** Check the row's repository out at `branch` from now on; rejects when the config cannot be written. */
  changeBranch: (row: SourceRow, branch: string) => Promise<void>;
  /** Detach the row's repository from the project, as one backend run (#1042). */
  detach: (row: SourceRow) => void;
  /** Rows whose detach is running, by row id. */
  detaching: ReadonlySet<string>;
  /** Open the sync's run in Organization › Background work. */
  openSyncRun: (runId: string) => void;
}

/** Organization › Background work, the screen that lists `studio-tasks` runs (`organization-mfe/mfe.json`). */
export const BACKGROUND_WORK_ROUTE = '/organization/tasks';

export function useSourceRowActions(
  projectId: string,
  workspaceId: string | null,
  orgId: string
): SourceRowActions {
  const bridge = useMfeBridge();
  const cache = useQueryCache();
  const { byId, loading, failed, providerName } = useSourceConnections(orgId, projectId);
  const { detach, detaching } = useSourceDetach(projectId);

  const syncNow = useCallback(
    (row: SourceRow, retry: boolean) => {
      if (retry) {
        retryRepoSync(projectId, row.fullPath);
        return;
      }
      const source = {
        connection_id: row.connectionId,
        full_path: row.fullPath,
        clone_url: row.cloneUrl,
      };
      eventBus.emit('mfe/artifacts/repos-added', {
        projectId,
        workspaceId,
        ...syncPlan([source], byId),
      });
    },
    [projectId, workspaceId, byId]
  );

  const cancelSync = useCallback(
    (row: SourceRow) => cancelRepoSync(projectId, row.fullPath),
    [projectId]
  );

  // The tab that claims a source is a kit's, another realm: the source goes through the shared
  // query cache, which the tab reads on mount, and the tab is opened by the shell.
  const sourceRoute = useLandingRoute('source');
  const openSpecs = useMemo(
    () =>
      sourceRoute
        ? (row: SourceRow) => {
            handOffSource(cache, projectId, row.fullPath);
            openScreen(bridge, sourceRoute);
          }
        : null,
    [cache, projectId, bridge, sourceRoute]
  );

  const uploadsRoute = useLandingRoute('uploads');
  const openUploads = useMemo(
    () => (uploadsRoute ? () => openScreen(bridge, uploadsRoute) : null),
    [bridge, uploadsRoute]
  );

  const changeShareMode = useCallback(
    (row: SourceRow, mode: ShareMode) => {
      if (mode === row.shareMode) return;
      eventBus.emit('mfe/projects/source-share-mode-requested', {
        projectId,
        rowId: row.id,
        connectionId: row.connectionId,
        fullPath: row.fullPath,
        mode,
      });
    },
    [projectId]
  );

  const changeBranch = useCallback(
    async (row: SourceRow, branch: string) => {
      // The config is one value written whole: read fresh, change this
      // entry's branch, write everything else back as it was.
      const accounts = apiRegistry.getService(AccountsApiService);
      const read = projectConfigQuery(accounts, projectId);
      const config = (await read.fetch({ staleTime: 0 }))?.value ?? {};
      const sources = withBranch(config.sources ?? [], { connection_id: row.connectionId, full_path: row.fullPath }, branch);
      await accounts.putTenantMetadata<ProjectConfig>(projectId, PROJECT_CONFIG_TYPE).fetch({ ...config, sources });
      void cache.invalidate(read);
    },
    [projectId, cache]
  );

  const openSyncRun = useCallback(
    (runId: string) => openScreen(bridge, BACKGROUND_WORK_ROUTE, syncRunView(runId) ?? undefined),
    [bridge]
  );

  const connectionsRead = !loading && !failed;
  return useMemo(
    () => ({
      connectionsRead,
      providerName,
      syncNow,
      cancelSync,
      openSpecs,
      openUploads,
      changeShareMode,
      changeBranch,
      detach,
      detaching,
      openSyncRun,
    }),
    [
      connectionsRead,
      providerName,
      syncNow,
      cancelSync,
      openSpecs,
      openUploads,
      changeShareMode,
      changeBranch,
      detach,
      detaching,
      openSyncRun,
    ]
  );
}
