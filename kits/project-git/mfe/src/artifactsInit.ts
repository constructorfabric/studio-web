/**
 * Project › Artifacts' app, for its entry alone (`./artifacts`): a link
 * straight to the tab mounts it without the project frame, so its realm
 * registers what the tab needs. The Activity entry and the Overview's
 * widgets keep their own, lighter app (`init.ts`).
 *
 * Its API services, the framework's effects and i18n, the shared query cache,
 * and the artifact sync on this realm's project scope (what this kit's watch
 * over the open project and Sources start, followed here too). Upload
 * documents above the list is another kit's contribution, in its own realm.
 */

import { createFrontX, apiRegistry, effects, i18n, queryCacheShared, registerSlice } from '@gears-frontx/react';
import {
  AccountsApiService,
  ConnectorsApiService,
  StudioEventsApiService,
  StudioTasksApiService,
  authShared,
} from '@constructor-studio/mfe-shared';
import { ArtifactIngestApiService } from '@constructor-studio/project-git-shared/artifacts';
import { artifactSyncSlice, initArtifactSyncEffects } from '@constructor-studio/project-git-shared/artifacts/sync';
import { projectScope } from './scope';

// Register API services BEFORE build so plugin sync finds them.
// studio-artifact-ingest (the list, its counts and the syncs), account-management
// (the project's name and config), studio-connector (the connections a sync
// resolves a source against), and studio-tasks and studio-events for a sync's
// runs, followed to their end.
apiRegistry.register(ArtifactIngestApiService);
apiRegistry.register(AccountsApiService);
apiRegistry.register(ConnectorsApiService);
apiRegistry.register(StudioTasksApiService);
apiRegistry.register(StudioEventsApiService);
apiRegistry.initialize();

// authShared(): the host's auth plugin lives in the host's realm, so without it
// every read goes out with no bearer and answers 401.
const mfeApp = createFrontX().use(effects()).use(i18n()).use(queryCacheShared()).use(authShared()).build();

// The artifact sync (project-git-shared's, which this kit's part of the frame registers in its
// own realm too): opening a project here lists the gear's syncs in flight for
// it, under its organization as well, and follows them, whichever realm asked.
registerSlice(artifactSyncSlice, (dispatch) => initArtifactSyncEffects(dispatch, mfeApp, projectScope));

export { mfeApp };
