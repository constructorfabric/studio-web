/**
 * The Specs kit's app, for both its entries (Workspace › Document types and
 * Project › Specs): its API services, the framework's effects and i18n, the
 * shared query cache, and Specs' slices with their effects. The Document
 * types editor keeps its working copy in component state.
 */

import { createFrontX, apiRegistry, effects, i18n, queryCacheShared, registerSlice } from '@gears-frontx/react';
import {
  AccountsApiService,
  StudioEventsApiService,
  StudioTasksApiService,
  authShared,
} from '@constructor-studio/mfe-shared';
import { DocumentsApiService } from '@constructor-studio/project-specs-shared/documents';
import { documentUploadSlice, initDocumentUploadEffects } from '@constructor-studio/project-specs-shared/documents/upload';
import { DocumentTypesApiService } from './api/DocumentTypesApiService';
import { SpecQualityApiService } from './api/SpecQualityApiService';
import { initSpecsCheckEffects } from './effects/specsCheckEffects';
import { initSpecsScopeEffects } from './effects/specsScopeEffects';
import { initTypeDecisionEffects } from './effects/typeDecisionEffects';
import { projectScope } from './scope';
import { specsCheckSlice } from './slices/specsCheckSlice';
import { specsFilterSlice } from './slices/specsFilterSlice';
import { specsScopeSlice } from './slices/specsScopeSlice';
import { typeDecisionSlice } from './slices/typeDecisionSlice';

// Register API services BEFORE build so plugin sync finds them.
// studio-documents (the workspace's types; a project's specs, their types and
// pipeline, and the documents an upload adds) and studio-spec-quality (whether
// a check can run); account-management for the project's name, and
// studio-events and studio-tasks for a check's runs, followed to their end.
apiRegistry.register(DocumentTypesApiService);
apiRegistry.register(DocumentsApiService);
apiRegistry.register(SpecQualityApiService);
apiRegistry.register(AccountsApiService);
apiRegistry.register(StudioEventsApiService);
apiRegistry.register(StudioTasksApiService);
apiRegistry.initialize();

// authShared(): the host's auth plugin lives in the host's realm, so without it
// every read goes out with no bearer and answers 401.
const mfeApp = createFrontX().use(effects()).use(i18n()).use(queryCacheShared()).use(authShared()).build();

// Specs' state starts over on another project: the scope the root sets, followed into the store.
registerSlice(specsScopeSlice, (dispatch) => initSpecsScopeEffects(dispatch, mfeApp, projectScope));
registerSlice(specsFilterSlice);
// A type decision drops the frame's cached Specs counts per source, on the app-bound QueryClient.
registerSlice(typeDecisionSlice, (dispatch) => initTypeDecisionEffects(dispatch, mfeApp));
// Check's runs, followed here so a check outlives a switch of tab or project.
registerSlice(specsCheckSlice, initSpecsCheckEffects);
// Upload documents (mfe-shared's, which the project frame registers in its own
// realm too): the panel's rows are sent here, the documents read invalidated
// on the app-bound QueryClient, and the panel emptied when another project opens.
registerSlice(documentUploadSlice, (dispatch) => initDocumentUploadEffects(dispatch, mfeApp, projectScope));

export { mfeApp };
