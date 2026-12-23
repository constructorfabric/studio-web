/**
 * Project › Sources' Upload documents, the Specs kit's (`project-specs`) part
 * of the frame's Sources: `.md` and `.txt` files added to the project as
 * Studio documents (studio-documents, this kit's gear). The frame draws an
 * anchor above its list (`project.sources.content`) and names no kit; the
 * shell mounts this there. The button, the panel of the files picked and the
 * toasts of what was added are this realm's, on its project scope
 * (`scope.ts`, `init.ts`); what an upload adds reaches the frame's list
 * through the shared documents read.
 */

import React, { useEffect } from 'react';
import { apiRegistry, useApiQuery, useSharedProperty } from '@gears-frontx/react';
import {
  AccountsApiService,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  WorkspaceProvider,
  useHostChrome,
  useOrganizationId,
} from '@constructor-studio/mfe-shared';
import {
  UploadDocumentsButton,
  UploadPanel,
  useUploadToasts,
} from '@constructor-studio/project-specs-shared/documents/upload';
import { projectScope } from './scope';
import styles from './SourcesUploadsRoot.module.css';

/** The button, then the panel, which names the project its files go to. */
const SourcesUploads: React.FC<{ projectId: string }> = ({ projectId }) => {
  const accounts = apiRegistry.getService(AccountsApiService);
  const { data: project } = useApiQuery(accounts.getTenant({ tenantId: projectId }));
  return (
    <>
      <div className={styles.actions}>
        <UploadDocumentsButton projectId={projectId} section="sources" />
      </div>
      {project && <UploadPanel projectId={projectId} projectName={project.name} section="sources" />}
    </>
  );
};

SourcesUploads.displayName = 'SourcesUploads';

export const SourcesUploadsRoot: React.FC = () => {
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
        {projectId && <SourcesUploads key={projectId} projectId={projectId} />}
      </WorkspaceProvider>
    </div>
  );
};

SourcesUploadsRoot.displayName = 'SourcesUploadsRoot';
