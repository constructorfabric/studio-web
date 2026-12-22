/**
 * The Assistant kit's app: the profile's model keys client, the framework's
 * i18n, the shared query cache, and the shared session (the panel's reads go
 * out with the person's bearer).
 */

import { createFrontX, apiRegistry, i18n, queryCacheShared } from '@gears-frontx/react';
import { authShared } from '@constructor-studio/mfe-shared';
import { ProfileKeysApiService } from './api/ProfileKeysApiService';

apiRegistry.register(ProfileKeysApiService);
apiRegistry.initialize();

const mfeApp = createFrontX().use(i18n()).use(queryCacheShared()).use(authShared()).build();

export { mfeApp };
