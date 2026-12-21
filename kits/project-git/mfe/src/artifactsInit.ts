/**
 * Project › Artifacts' app, for its entry alone (`./artifacts`): a link
 * straight to the tab mounts it without the project frame, so its realm
 * registers what the tab needs. The Activity entry and the Overview's
 * widgets keep their own, lighter app (`init.ts`).
 *
 * Its API services, the framework's effects and i18n, the shared query cache,
 * and two of mfe-shared's engines on this realm's project scope: the artifact
 * sync (what the frame's Sources and first import start, followed here too)
 * and Upload documents.
 */

import { createFrontX, apiRegistry, effects, i18n, queryCacheShared, registerSlice } from '@gears-frontx/react';
import {
  AccountsApiService,
  ConnectorsApiService,
  StudioEventsApiService,
  StudioTasksApiService,
  authShared,
} from '@constructor-studio/mfe-shared';
import { ArtifactIngestApiService } from '@constructor-studio/mfe-shared/artifacts';
import { artifactSyncSlice, initArtifactSyncEffects } from '@constructor-studio/mfe-shared/artifacts/sync';
import { DocumentsApiService } from '@constructor-studio/project-specs-shared/documents';
import { documentUploadSlice, initDocumentUploadEffects } from '@constructor-studio/project-specs-shared/documents/upload';
import { projectScope } from './scope';

// Register API services BEFORE build so plugin sync finds them.
// studio-artifact-ingest (the list, its counts and the syncs), studio-documents
// (the project's own documents, and what an upload adds), account-management
// (the project's name and config), studio-connector (the connections a sync
// resolves a source against), and studio-tasks and studio-events for a sync's
// runs, followed to their end.
apiRegistry.register(ArtifactIngestApiService);
apiRegistry.register(DocumentsApiService);
apiRegistry.register(AccountsApiService);
apiRegistry.register(ConnectorsApiService);
apiRegistry.register(StudioTasksApiService);
apiRegistry.register(StudioEventsApiService);
apiRegistry.initialize();

// authShared(): the host's auth plugin lives in the host's realm, so without it
// every read goes out with no bearer and answers 401.
const mfeApp = createFrontX().use(effects()).use(i18n()).use(queryCacheShared()).use(authShared()).build();

// The artifact sync (mfe-shared's, which the project frame registers in its
// own realm too): opening a project here lists the gear's syncs in flight for
// it, under its organization as well, and follows them, whichever realm asked.
registerSlice(artifactSyncSlice, (dispatch) => initArtifactSyncEffects(dispatch, mfeApp, projectScope));
// Upload documents (mfe-shared's, which the frame and the Specs tab register
// in their realms too): the panel's rows are sent here, the documents read
// invalidated on the app-bound QueryClient, and the panel emptied when another
// project opens.
registerSlice(documentUploadSlice, (dispatch) => initDocumentUploadEffects(dispatch, mfeApp, projectScope));

export { mfeApp };
