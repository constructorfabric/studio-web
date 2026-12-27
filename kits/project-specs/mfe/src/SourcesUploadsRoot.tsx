/**
 * Upload documents, the Specs kit's (`project-specs`) part of a list of the
 * project's sources or files that another screen draws: `.md` and `.txt`
 * files added to the project as Studio documents (studio-documents, this
 * kit's gear). Two anchors name no kit and are filled from here:
 *
 * - the frame's Sources, above its list (`project.sources.content`): the
 *   button, the panel of the files picked, and the kit's column of the
 *   sources' list — the specs from each source and the uploaded files' row
 *   (`usePublishSpecsFacts`);
 * - the Git kit's Artifacts, above its list (`project.files.content`): the
 *   button, the panel, and the project's own documents, which that list shows
 *   first (`useShareDocuments`).
 *
 * The toasts of what was added are this realm's, on its project scope
 * (`scope.ts`, `init.ts`).
 */

import React, { useEffect } from 'react';
import { apiRegistry, useApiQuery, useSharedProperty } from '@gears-frontx/react';
import {
  AccountsApiService,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  WorkspaceProvider,
  useHostChrome,
  useOrganizationId,
  useWorkspace,
} from '@constructor-studio/mfe-shared';
import {
  UploadDocumentsButton,
  UploadPanel,
  useUploadToasts,
} from '@constructor-studio/project-specs-shared/documents/upload';
import { projectScope } from './scope';
import { usePublishSpecsFacts } from './shared/usePublishSpecsFacts';
import { useShareDocuments } from './shared/useShareDocuments';
import styles from './SourcesUploadsRoot.module.css';

/** Where the upload is drawn: the frame's Sources, or the Git kit's Artifacts. */
export type UploadsPlace = 'sources' | 'artifacts';

/** What the kit tells the list beside it: the sources' column, or the project's own documents. */
const Told: React.FC<{ projectId: string; place: UploadsPlace }> = ({ projectId, place }) => {
  const { workspace } = useWorkspace();
  const workspaceId = workspace?.id ?? null;
  return place === 'sources' ? (
    <SpecsFacts projectId={projectId} workspaceId={workspaceId} />
  ) : (
    <SharedDocuments projectId={projectId} workspaceId={workspaceId} />
  );
};

Told.displayName = 'Told';

const SpecsFacts: React.FC<{ projectId: string; workspaceId: string | null }> = ({ projectId, workspaceId }) => {
  usePublishSpecsFacts(projectId, workspaceId);
  return null;
};

const SharedDocuments: React.FC<{ projectId: string; workspaceId: string | null }> = ({ projectId, workspaceId }) => {
  useShareDocuments(projectId, workspaceId);
  return null;
};

/** The button, then the panel, which names the project its files go to. */
const Uploads: React.FC<{ projectId: string; place: UploadsPlace }> = ({ projectId, place }) => {
  const accounts = apiRegistry.getService(AccountsApiService);
  const { data: project } = useApiQuery(accounts.getTenant({ tenantId: projectId }));
  return (
    <>
      <Told projectId={projectId} place={place} />
      <div className={styles.actions}>
        <UploadDocumentsButton projectId={projectId} section={place} />
      </div>
      {project && <UploadPanel projectId={projectId} projectName={project.name} section={place} />}
    </>
  );
};

Uploads.displayName = 'Uploads';

export const SourcesUploadsRoot: React.FC<{ place?: UploadsPlace }> = ({ place = 'sources' }) => {
  const published = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  const projectId = typeof published === 'string' && published ? published : null;
  // A project's documents are filed under its organization, which for a platform administrator is not home.
  const organizationId = useOrganizationId();
  const { containerRef, dataTheme } = useHostChrome();

  useEffect(() => {
    projectScope.set({ projectId, organizationId });
  }, [projectId, organizationId]);

  // Here, not in the list: an upload's toast outlives a switch of project.
  useUploadToasts();

  return (
    <div ref={containerRef} className={styles.root} data-theme={dataTheme}>
      <WorkspaceProvider>
        {/* Keyed by the project: another project's files are another panel. */}
        {projectId && <Uploads key={projectId} projectId={projectId} place={place} />}
      </WorkspaceProvider>
    </div>
  );
};

SourcesUploadsRoot.displayName = 'SourcesUploadsRoot';
