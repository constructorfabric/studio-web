/**
 * The app of this kit's part of the project frame: Sources' list, Settings ›
 * Repositories, Overview's Repositories and the watch over the open project
 * (`project.frame`), each a slot contribution of its own (`./sources*`
 * entries). Their API services, the framework's effects and i18n, the shared
 * query cache, and the repository sync on this realm's project scope.
 */

import { createFrontX, apiRegistry, effects, i18n, queryCacheShared, registerSlice } from '@gears-frontx/react';
import {
  AccountsApiService,
  ConnectorsApiService,
  StudioEventsApiService,
  StudioTasksApiService,
  authShared,
  createProjectScope,
} from '@constructor-studio/mfe-shared';
import { ArtifactIngestApiService } from '@constructor-studio/project-git-shared/artifacts';
import { artifactSyncSlice, initArtifactSyncEffects } from '@constructor-studio/project-git-shared/artifacts/sync';

// Register API services BEFORE build so plugin sync finds them.
// studio-artifact-ingest (the repositories' nodes, activity, clones and the
// syncs), account-management (the project's config), studio-connector (the
// connections a sync resolves a source against), and studio-tasks and
// studio-events for a sync's runs, followed to their end.
apiRegistry.register(ArtifactIngestApiService);
apiRegistry.register(AccountsApiService);
apiRegistry.register(ConnectorsApiService);
apiRegistry.register(StudioTasksApiService);
apiRegistry.register(StudioEventsApiService);
apiRegistry.initialize();

// authShared(): the host's auth plugin lives in the host's realm, so without it
// every read goes out with no bearer and answers 401.
const mfeApp = createFrontX().use(effects()).use(i18n()).use(queryCacheShared()).use(authShared()).build();

/** The project these contributions are drawn for, and its organization: each root sets it. */
export const sourcesScope = createProjectScope();

// The repository sync: opening a project here lists the gear's syncs in flight
// for it, under its organization as well, and follows them, whichever realm asked.
registerSlice(artifactSyncSlice, (dispatch) => initArtifactSyncEffects(dispatch, mfeApp, sourcesScope));

export { mfeApp };
