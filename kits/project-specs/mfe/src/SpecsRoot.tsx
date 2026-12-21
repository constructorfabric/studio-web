/**
 * Project › Specs, the Specs kit's (`project-specs`) project tab: the
 * project's specifications, their types and their quality. It was a section
 * of the project frame (projects-mfe); it is an entry of its own here, and the
 * shell still relays it as the `specs` section. A link straight to it mounts
 * this entry alone, so everything the tab needs is this realm's.
 */

import React, { useEffect } from 'react';
import { apiRegistry, useApiQuery, useAppSelector, useSharedProperty } from '@gears-frontx/react';
import {
  AccountsApiService,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  WorkspaceProvider,
  useEverLoaded,
  useHostChrome,
  useOrganizationId,
} from '@constructor-studio/mfe-shared';
import { PageLoading, ProjectPage } from '@constructor-studio/mfe-shared/page';
import { useUploadToasts } from '@constructor-studio/project-specs-shared/documents/upload';
import { useSpecsSectionTranslations, useSpecsText } from './i18n';
import { projectScope } from './scope';
import { SPECS_SCOPE_SLICE_KEY } from './slices/specsScopeSlice';
import { useSpecsCheckToasts } from './shared/useSpecsCheckToasts';
import { PlaceholderSection } from './screens/specs/PlaceholderSection';
import { SpecsActions } from './screens/specs/SpecsActions';
import { SpecsSection } from './screens/specs/SpecsSection';
import styles from './SpecsRoot.module.css';

const Loading: React.FC = () => (
  <ProjectPage title={null} busy>
    <PageLoading />
  </ProjectPage>
);

/** The tab for one project: its name, for the toasts and the footer, then the list. */
const SpecsPage: React.FC<{ projectId: string }> = ({ projectId }) => {
  const { isLoaded, error } = useSpecsSectionTranslations();
  const everLoaded = useEverLoaded(isLoaded);
  const t = useSpecsText();
  const accounts = apiRegistry.getService(AccountsApiService);
  const { data: project, isLoading, isError } = useApiQuery(accounts.getTenant({ tenantId: projectId }));

  if ((!everLoaded && !error) || isLoading) return <Loading />;
  if (isError || !project) {
    return (
      <ProjectPage title={t('section_specs')} section="specs">
        <PlaceholderSection title={t('error_title')} note={t('error_hint')} />
      </ProjectPage>
    );
  }
  return (
    <ProjectPage
      title={t('section_specs')}
      actions={<SpecsActions projectId={projectId} projectName={project.name} />}
      section="specs"
    >
      <SpecsSection projectId={projectId} projectName={project.name} />
    </ProjectPage>
  );
};

SpecsPage.displayName = 'SpecsPage';

export const SpecsRoot: React.FC = () => {
  const published = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  const projectId = typeof published === 'string' && published ? published : null;
  // A project's documents are filed under its organization, which for a platform administrator is not home.
  const organizationId = useOrganizationId();
  const { containerRef, dataTheme } = useHostChrome();

  useEffect(() => {
    projectScope.set({ projectId, organizationId });
  }, [projectId, organizationId]);

  // Here, not in the section: a check's toast outlives a switch of project, and leaving the tab says it goes on.
  useSpecsCheckToasts();
  useUploadToasts();

  // Drawn only once the Specs slices have started over for this project: before, the
  // list would seed its search and filters from the last project's.
  const scoped = useAppSelector((state) => state[SPECS_SCOPE_SLICE_KEY].projectId);

  return (
    <div ref={containerRef} className={styles.root} data-theme={dataTheme}>
      <WorkspaceProvider>
        {projectId && scoped === projectId ? <SpecsPage key={projectId} projectId={projectId} /> : <Loading />}
      </WorkspaceProvider>
    </div>
  );
};

SpecsRoot.displayName = 'SpecsRoot';
