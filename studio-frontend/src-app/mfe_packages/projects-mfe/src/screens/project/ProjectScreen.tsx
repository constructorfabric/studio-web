import {
  AccountsApiService,
  KitContentSlot,
  TenantRemovalApiService,
  openPlace,
} from '@constructor-studio/mfe-shared';
import React from 'react';
import {
  apiRegistry,
  useApiQuery,
  useAppSelector,
  useMfeBridge,
} from '@gears-frontx/react';
import { PageLoading, ProjectPage } from '@constructor-studio/mfe-shared/page';
import { useOrganization, useWorkspace } from '@constructor-studio/mfe-shared';
import { useProjectScreenTranslations, useProjectText } from '../../i18n';
import { NAV_SLICE_KEY, type ProjectSection } from '../../slices/navSlice';
import { PlaceholderSection } from './sections/PlaceholderSection';
import { OverviewSection } from './sections/overview/OverviewSection';
import { SourcesSection } from './sections/sources/SourcesSection';
import { SettingsSection } from './sections/settings/SettingsSection';
import { SourcesActions } from './sections/sources/SourcesActions';
import { useProjectSettings } from '../../shared/useProjectSettings';

/**
 * A section's buttons in the project header, given the open project. A kit's
 * tab is its kit's MFE's, which draws its header itself.
 */
const SECTION_ACTIONS: Partial<
  Record<ProjectSection, React.FC<{ projectId: string; projectName: string }>>
> = {
  sources: SourcesActions,
};

interface ProjectScreenProps {
  projectId: string;
}

export const ProjectScreen: React.FC<ProjectScreenProps> = ({ projectId }) => {
  const { isLoaded, error: translationsFailed } = useProjectScreenTranslations();
  const t = useProjectText();
  const accounts = apiRegistry.getService(AccountsApiService);
  const removal = apiRegistry.getService(TenantRemovalApiService);
  const bridge = useMfeBridge();
  const {
    data: project,
    refetch: refreshProject,
    isLoading,
    isError,
  } = useApiQuery(accounts.getTenant({ tenantId: projectId }));
  const section = useAppSelector((state) => state[NAV_SLICE_KEY].section);

  const { org } = useOrganization();
  // An archived project is read only: nothing is imported or synced into it.
  const archived = useProjectSettings(projectId).settings?.archived === true;
  const { workspace } = useWorkspace();

  const busy = (!isLoaded && !translationsFailed) || isLoading;
  const Actions = SECTION_ACTIONS[section];

  const actions = () => {
    if (busy || !project || !Actions) return null;
    return <Actions projectId={projectId} projectName={project.name} />;
  };

  const body = () => {
    if (busy) return <PageLoading label={t('loading')} />;
    if (isError || !project) {
      return <PlaceholderSection title={t('error_title')} note={t('error_hint')} />;
    }

    switch (section) {
      case 'overview':
        return (
          <OverviewSection
            projectId={projectId}
            orgId={org?.id ?? null}
            projectName={project.name}
            createdAt={project.created_at}
          />
        );
      case 'sources':
        return <SourcesSection projectId={projectId} />;
      case 'settings':
        return (
          <SettingsSection
            projectId={projectId}
            projectName={project.name}
            onRenamed={() => void refreshProject()}
            remove={() => removal.deleteProject(projectId).fetch(undefined)}
            onDeleted={() => {
              // Up a level: the workspace it was in, else its organization.
              if (!org) return;
              openPlace(bridge, workspace ? { organizationId: org.id, workspaceId: workspace.id } : { organizationId: org.id });
            }}
          />
        );
    }
  };

  const help = section === 'overview' ? t('help_overview') : undefined;

  return (
    <ProjectPage
      title={t(`section_${section}`)}
      busy={busy}
      help={help}
      helpLabel={t('help_label')}
      actions={actions()}
      section={section}
    >
      {/*
        A kit's watch over the open project, drawing nothing: such as its
        sources' first import and their sync. Not in an archived project,
        which nothing is imported or synced into.
      */}
      {org && !archived && <KitContentSlot name="project.frame" />}
      {body()}
    </ProjectPage>
  );
};

ProjectScreen.displayName = 'ProjectScreen';
