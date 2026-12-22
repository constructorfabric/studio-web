import {
  AccountsApiService,
  TenantRemovalApiService,
  openPlace,
  openScreen,
  type ProjectSource,
} from '@constructor-studio/mfe-shared';
import React, { useEffect, useRef } from 'react';
import {
  apiRegistry,
  useApiQuery,
  useAppSelector,
  useMfeBridge,
} from '@gears-frontx/react';
import { PageLoading, ProjectPage } from '@constructor-studio/mfe-shared/page';
import { useOrganization, useWorkspace } from '@constructor-studio/mfe-shared';
import { useProjectScreenTranslations, useProjectText } from '../../i18n';
import { useArtifactCount } from '@constructor-studio/mfe-shared/artifacts/read';
import { useArtifactImport, useSyncTranslations } from '@constructor-studio/mfe-shared/artifacts/sync';
import { useSourcesSync } from '../../shared/useSourcesSync';
import { NAV_SLICE_KEY, type ProjectSection } from '../../slices/navSlice';
import { useLandingRoute } from '../../shared/useLandingRoute';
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

interface ImportWatchProps {
  projectId: string;
  orgId: string;
  workspaceId: string | null;
  artifactCount: number;
  sources: readonly ProjectSource[];
  artifactsRead: boolean;
  section: ProjectSection;
}

/**
 * Starts a project's first import, and brings the person to where its rows
 * arrive: the project tab whose kit claims the first import
 * (`presentation.landing`), opened through the shell. Only from Overview,
 * where a project opens: a section the person chose is left alone. With no tab
 * claiming it (its kit off) the import starts and the frame stays.
 */
const ImportWatch: React.FC<ImportWatchProps> = ({
  projectId,
  orgId,
  workspaceId,
  artifactCount,
  sources,
  artifactsRead,
  section,
}) => {
  const bridge = useMfeBridge();
  const landingRoute = useLandingRoute('first-import');
  // Read when the import starts, not a reason to start it: kept current by
  // the effect below, which runs before the import's.
  const landing = useRef({ route: landingRoute, section });
  useEffect(() => {
    landing.current = { route: landingRoute, section };
  }, [landingRoute, section]);
  const { isFirstImport, start } = useArtifactImport({
    projectId,
    workspaceId,
    orgId,
    sources,
    artifactCount,
    artifactsRead,
  });
  useSourcesSync({
    projectId,
    workspaceId,
    orgId,
    sources,
    sourcesRead: artifactsRead,
    isFirstImport,
  });

  useEffect(() => {
    if (!isFirstImport) return;
    start();
    const { route, section: open } = landing.current;
    if (route && open === 'overview') openScreen(bridge, route);
  }, [isFirstImport, start, bridge]);

  return null;
};

ImportWatch.displayName = 'ImportWatch';

interface ProjectScreenProps {
  projectId: string;
}

export const ProjectScreen: React.FC<ProjectScreenProps> = ({ projectId }) => {
  const { isLoaded, error: translationsFailed } = useProjectScreenTranslations();
  // The sync engine's words, for why a repository's sync stopped: the Last sync cell
  // (`LastSyncCell`) says it in Sources and in Settings' Repositories card.
  useSyncTranslations();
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
  const {
    total: artifactCount,
    sources,
    loading: artifactsLoading,
    failed: artifactsFailed,
  } = useArtifactCount(projectId);
  const artifactsRead = !artifactsLoading && !artifactsFailed;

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
        return <SourcesSection projectId={projectId} projectName={project.name} />;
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
      {org && !archived && (
        <ImportWatch
          projectId={projectId}
          orgId={org.id}
          workspaceId={workspace?.id ?? null}
          artifactCount={artifactCount}
          sources={sources}
          artifactsRead={artifactsRead}
          section={section}
        />
      )}
      {body()}
    </ProjectPage>
  );
};

ProjectScreen.displayName = 'ProjectScreen';
