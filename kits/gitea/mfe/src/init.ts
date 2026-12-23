/**
 * The Gitea kit's app: its API service (studio-gitea's runner settings and
 * runners, studio-connector's ready Git spaces), the framework's i18n and the
 * shared query cache. No slices: the section keeps its working copy in
 * component state.
 */

import { createFrontX, apiRegistry, i18n, queryCacheShared } from '@gears-frontx/react';
import { authShared } from '@constructor-studio/mfe-shared';
import { GiteaApiService } from './api/GiteaApiService';

apiRegistry.register(GiteaApiService);
apiRegistry.initialize();

// authShared(): the host's auth plugin lives in the host's realm, so without it
// every read goes out with no bearer and answers 401.
const mfeApp = createFrontX().use(i18n()).use(queryCacheShared()).use(authShared()).build();

export { mfeApp };
