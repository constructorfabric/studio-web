/**
 * Project › Artifacts, the Git collaboration kit's (`project-git`) project
 * tab: what the project's repositories hold, as the artifact graph has it
 * (studio-artifact-ingest), with the project's own uploaded documents first.
 * It was a section of the project frame (projects-mfe); it is an entry of its
 * own here, and the shell still relays it as the `artifacts` section. A link
 * straight to it mounts this entry alone, so everything the tab needs is this
 * realm's: the artifact sync and Upload documents run on its own scope
 * (`scope.ts`, `artifactsInit.ts`).
 */

import React, { useEffect } from 'react';
import { apiRegistry, useApiQuery, useSharedProperty } from '@gears-frontx/react';
import {
  AccountsApiService,
  OrganizationProvider,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  WorkspaceProvider,
  useEverLoaded,
  useHostChrome,
  useOrganizationId,
} from '@constructor-studio/mfe-shared';
import { PageLoading, ProjectPage } from '@constructor-studio/mfe-shared/page';
import { useSyncTranslations } from '@constructor-studio/mfe-shared/artifacts/sync';
import { useUploadToasts } from '@constructor-studio/project-specs-shared/documents/upload';
import { useArtifactsSectionTranslations, useArtifactsText } from './i18n';
import { projectScope } from './scope';
import { ArtifactsActions } from './screens/artifacts/ArtifactsActions';
import { ArtifactsSection } from './screens/artifacts/ArtifactsSection';
import { PlaceholderSection } from './screens/artifacts/PlaceholderSection';
import styles from './ArtifactsRoot.module.css';

const Loading: React.FC = () => (
  <ProjectPage title={null} busy>
    <PageLoading />
  </ProjectPage>
);

/** The tab for one project: its name, for the upload panel, then the list. */
const ArtifactsPage: React.FC<{ projectId: string }> = ({ projectId }) => {
  const { isLoaded, error } = useArtifactsSectionTranslations();
  const everLoaded = useEverLoaded(isLoaded);
  const t = useArtifactsText();
  const accounts = apiRegistry.getService(AccountsApiService);
  const { data: project, isLoading, isError } = useApiQuery(accounts.getTenant({ tenantId: projectId }));

  if ((!everLoaded && !error) || isLoading) return <Loading />;
  if (isError || !project) {
    return (
      <ProjectPage title={t('section_artifacts')} section="artifacts">
        <PlaceholderSection title={t('error_title')} note={t('error_hint')} />
      </ProjectPage>
    );
  }
  return (
    <ProjectPage title={t('section_artifacts')} actions={<ArtifactsActions projectId={projectId} />} section="artifacts">
      <ArtifactsSection projectId={projectId} projectName={project.name} />
    </ProjectPage>
  );
};

ArtifactsPage.displayName = 'ArtifactsPage';

export const ArtifactsRoot: React.FC = () => {
  const published = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  const projectId = typeof published === 'string' && published ? published : null;
  // A project's syncs are filed under its organization, which for a platform
  // administrator is not home: the sync lists that organization's runs too.
  const organizationId = useOrganizationId();
  const { containerRef, dataTheme } = useHostChrome();

  useEffect(() => {
    projectScope.set({ projectId, organizationId });
  }, [projectId, organizationId]);

  // Here, not in the section: an upload's toast outlives a switch of project.
  useUploadToasts();
  // The sync engine's words, for why a repository did not come through.
  useSyncTranslations();

  return (
    <div ref={containerRef} className={styles.root} data-theme={dataTheme}>
      <OrganizationProvider>
        <WorkspaceProvider>
          {/* Keyed by the project: another project is another list, from nothing. */}
          {projectId ? <ArtifactsPage key={projectId} projectId={projectId} /> : <Loading />}
        </WorkspaceProvider>
      </OrganizationProvider>
    </div>
  );
};

ArtifactsRoot.displayName = 'ArtifactsRoot';
