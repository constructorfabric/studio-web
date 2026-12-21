import { AccountsApiService, authShared } from '@constructor-studio/mfe-shared';
/**
 * MFE Bootstrap — executed once per loaded entry, NOT once per MFE.
 */
// @cpt-dod:cpt-frontx-dod-mfe-isolation-internal-dataflow:p1
// @cpt-flow:cpt-frontx-flow-mfe-isolation-mfe-bootstrap:p1

import {
  createFrontX,
  registerSlice,
  type RootState,
  apiRegistry,
  effects,
  i18n,
  queryCacheShared,
} from '@gears-frontx/react';
import { NAV_SLICE_KEY, navSlice } from './slices/navSlice';
import { createWizardSlice } from './slices/createSlice';
import { workspaceCreateSlice } from './slices/workspaceSlice';
import { sourcesConnectSlice } from './slices/sourcesConnectSlice';
import { initWizardEffects } from './effects/wizardEffects';
import { initWorkspaceEffects } from './effects/workspaceEffects';
import { initSourcesConnectEffects } from './effects/sourcesConnectEffects';
import { initSourceShareEffects } from './effects/sourceShareEffects';
import { sourceShareSlice } from './slices/sourceShareSlice';
import { ArtifactIngestApiService } from '@constructor-studio/mfe-shared/artifacts';
import { artifactSyncSlice, initArtifactSyncEffects } from '@constructor-studio/mfe-shared/artifacts/sync';
import { DocumentsApiService } from '@constructor-studio/mfe-shared/documents';
import { documentUploadSlice, initDocumentUploadEffects } from '@constructor-studio/mfe-shared/documents/upload';
import { ProjectSettingsApiService } from './api/ProjectSettingsApiService';
import { ProjectDeliveryApiService, ProjectPhaseApiService, ProjectStatusApiService } from './api/ProjectStatusApiService';
import {
  ConnectorsApiService,
  DomainModelApiService,
  StudioEventsApiService,
  StudioTasksApiService,
  TenantRemovalApiService,
  type ProjectScopeSource,
} from '@constructor-studio/mfe-shared';

// Register API services BEFORE build so plugin sync finds them.
// Six gears: account-management holds the projects themselves (tenants, since
// the studio-project gear was retired), studio-connector the source hosts the
// New project wizard imports from, studio-artifact-ingest the graph of what a
// project's repositories contain, studio-tasks the run each repository's sync
// is, studio-events the stream those runs are announced on, and studio-documents
// the journey-stage catalogue a new project is seeded from, the specs counted
// per source and the documents an upload adds. Specs itself is the
// project-specs kit's MFE (kits/project-specs/mfe).
apiRegistry.register(AccountsApiService);
apiRegistry.register(ConnectorsApiService);
apiRegistry.register(ArtifactIngestApiService);
apiRegistry.register(DocumentsApiService);
apiRegistry.register(ProjectSettingsApiService);
apiRegistry.register(ProjectStatusApiService);
apiRegistry.register(ProjectPhaseApiService);
// studio-environments: the path's stages 5-9, read only from a status without `stages`.
apiRegistry.register(ProjectDeliveryApiService);
apiRegistry.register(StudioTasksApiService);
apiRegistry.register(StudioEventsApiService);
// studio-domain-model: a project type's next step can wait on a field of the
// project's object (`done_when = "field:<name>"`, ADR-0073).
apiRegistry.register(DomainModelApiService);
// studio-organizations: deleting the project from its Settings.
apiRegistry.register(TenantRemovalApiService);
apiRegistry.initialize();

// Create only the local MFE app shell.
// queryCacheShared() joins the host-owned QueryClient without reconfiguring it.
const mfeApp = createFrontX()
  .use(effects())
  .use(i18n())
  .use(queryCacheShared())
  .use(authShared())
  .build();

// Register slices with effects (needs store from build())
registerSlice(navSlice);
// The wizard's effect takes the app as well as the dispatch: it reads the
// workspace's projects for the announcement and drops the list screen's cached
// page, and both live on the app-bound QueryClient.
registerSlice(createWizardSlice, (dispatch) => initWizardEffects(dispatch, mfeApp));
registerSlice(workspaceCreateSlice, initWorkspaceEffects);
// The project this realm has open, and its organization, as the shared engines
// read them: the nav slice the shell's properties write.
const navScope: ProjectScopeSource = {
  get: () => {
    const nav = (mfeApp.store.getState() as RootState)[NAV_SLICE_KEY];
    return { projectId: nav.projectId, organizationId: nav.organizationId ?? null };
  },
};

// The import (mfe-shared's, which a kit's tab that shows it registers in its
// own realm too): its effect needs the app as well as the dispatch, for the
// realm's store and this realm's scope.
registerSlice(artifactSyncSlice, (dispatch) => initArtifactSyncEffects(dispatch, mfeApp, navScope));
registerSlice(sourcesConnectSlice, (dispatch) => initSourcesConnectEffects(dispatch, mfeApp));
// A source's "Changes" writes the config and drops its cached read, on the app-bound QueryClient.
registerSlice(sourceShareSlice, (dispatch) => initSourceShareEffects(dispatch, mfeApp));
// Upload documents (mfe-shared's, which a kit's tab that offers it registers
// in its own realm too): the panel's rows are sent here, the documents read
// invalidated on the app-bound QueryClient, and the panel emptied when this
// realm opens another project.
registerSlice(documentUploadSlice, (dispatch) => initDocumentUploadEffects(dispatch, mfeApp, navScope));

export { mfeApp };
