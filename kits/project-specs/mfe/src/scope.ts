/**
 * The project this realm has open, and its organization. Project › Specs'
 * root sets it from the host's properties (`SpecsRoot`); `init.ts` hands it
 * to what follows a project here: Upload documents (mfe-shared's engine) and
 * the Specs slices, which start over on another project.
 */

import { createProjectScope } from '@constructor-studio/mfe-shared';

export const projectScope = createProjectScope();
