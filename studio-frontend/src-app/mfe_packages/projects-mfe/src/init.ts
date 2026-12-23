import { AccountsApiService, authShared } from '@constructor-studio/mfe-shared';
/**
 * MFE Bootstrap — executed once per loaded entry, NOT once per MFE.
 */
// @cpt-dod:cpt-frontx-dod-mfe-isolation-internal-dataflow:p1
// @cpt-flow:cpt-frontx-flow-mfe-isolation-mfe-bootstrap:p1

import {
  createFrontX,
  registerSlice,
  apiRegistry,
  effects,
  i18n,
  queryCacheShared,
} from '@gears-frontx/react';
import { navSlice } from './slices/navSlice';
import { createWizardSlice } from './slices/createSlice';
import { workspaceCreateSlice } from './slices/workspaceSlice';
import { sourcesConnectSlice } from './slices/sourcesConnectSlice';
import { initWizardEffects } from './effects/wizardEffects';
import { initWorkspaceEffects } from './effects/workspaceEffects';
import { initSourcesConnectEffects } from './effects/sourcesConnectEffects';
import { ProjectSettingsApiService } from './api/ProjectSettingsApiService';
import { ProjectStatusApiService } from './api/ProjectStatusApiService';
import {
  ConnectorsApiService,
  DomainModelApiService,
  StudioEventsApiService,
  StudioTasksApiService,
  TenantRemovalApiService,
} from '@constructor-studio/mfe-shared';

// Register API services BEFORE build so plugin sync finds them.
// account-management holds the projects themselves (tenants, since the
// studio-project gear was retired) and their config, studio-connector the
// source hosts the New project wizard and Connect source pick from, and
// studio-tasks and studio-events the runs mfe-shared's readers follow. What is known of
// a project's sources and their sync is the kits' that fill the frame's
// anchors (Sources, Settings › Repositories, Overview, `project.frame`).
apiRegistry.register(AccountsApiService);
apiRegistry.register(ConnectorsApiService);
apiRegistry.register(ProjectSettingsApiService);
apiRegistry.register(ProjectStatusApiService);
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
registerSlice(sourcesConnectSlice, (dispatch) => initSourcesConnectEffects(dispatch, mfeApp));

export { mfeApp };
