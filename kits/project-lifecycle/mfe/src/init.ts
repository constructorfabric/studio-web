/**
 * The Project lifecycle kit's app: its API services, the framework's i18n
 * and the shared query cache. No slices: the template editor keeps its
 * working copy in component state, and the Timeline reads the Studio domain
 * model through mfe-shared's data layer.
 *
 * - `ProjectTemplatesApiService` -- Workspace › Project templates.
 * - `ProjectPhaseApiService` -- the Overview's phase (the kit's own function).
 */

import { createFrontX, apiRegistry, i18n, queryCacheShared } from '@gears-frontx/react';
import { authShared } from '@constructor-studio/mfe-shared';
import { ProjectTemplatesApiService } from './api/ProjectTemplatesApiService';
import { ProjectPhaseApiService } from './api/ProjectPhaseApiService';

apiRegistry.register(ProjectTemplatesApiService);
apiRegistry.register(ProjectPhaseApiService);
apiRegistry.initialize();

// authShared(): the host's auth plugin lives in the host's realm, so without it
// every read goes out with no bearer and answers 401.
const mfeApp = createFrontX().use(i18n()).use(queryCacheShared()).use(authShared()).build();

export { mfeApp };
