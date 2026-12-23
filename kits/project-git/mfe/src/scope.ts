/**
 * The project Project › Artifacts' realm has open, and its organization.
 * The tab's root sets it from the host's properties (`ArtifactsRoot`);
 * `artifactsInit.ts` hands it to what follows a project there, mfe-shared's
 * engines: the artifact sync (which lists the project's syncs in flight
 * under its organization too, so a platform administrator's in another
 * organization are found) and Upload documents.
 */

import { createProjectScope } from '@constructor-studio/mfe-shared';

export const projectScope = createProjectScope();
