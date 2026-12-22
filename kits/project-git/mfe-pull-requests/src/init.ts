import { apiRegistry, createFrontX, i18n, queryCacheShared, registerSlice } from '@gears-frontx/react';
import { authShared, createProjectScope } from '@constructor-studio/mfe-shared';
import { PullApi } from './api/PullApi';
import { pullSlice } from './slices/filter';

export const projectScope = createProjectScope();
apiRegistry.register(PullApi);
apiRegistry.initialize();
export const mfeApp = createFrontX().use(i18n()).use(queryCacheShared()).use(authShared()).build();
registerSlice(pullSlice);
