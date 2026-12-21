import {
  AccountsApiService,
  TenantRemovalApiService,
  openPlace,
  type ProjectSource,
} from '@constructor-studio/mfe-shared';
import React, { useEffect } from 'react';
import {
  apiRegistry,
  useApiQuery,
  useAppDispatch,
  useAppSelector,
  useMfeBridge,
} from '@gears-frontx/react';
import { PageLoading, ProjectPage } from '@constructor-studio/mfe-shared/page';
import { useOrganization, useWorkspace } from '@constructor-studio/mfe-shared';
import { useProjectScreenTranslations, useProjectText } from '../../i18n';
import { useArtifactCount } from '@constructor-studio/mfe-shared/artifacts/read';
import { useArtifactImport } from '@constructor-studio/mfe-shared/artifacts/sync';
import { useSourcesSync } from '../../shared/useSourcesSync';
import { NAV_SLICE_KEY, landOnFirstImport, type ProjectSection } from '../../slices/navSlice';
import { announceSection } from '../../actions/projectsActions';
import { PlaceholderSection } from './sections/PlaceholderSection';
import { ArtifactsSection } from './sections/ArtifactsSection';
import { OverviewSection } from './sections/overview/OverviewSection';
import { SpecsSection } from './sections/specs/SpecsSection';
import { SourcesSection } from './sections/sources/SourcesSection';
import { SettingsSection } from './sections/settings/SettingsSection';
import { SourcesActions } from './sections/sources/SourcesActions';
import { SpecsActions } from './sections/specs/SpecsActions';
import { UploadDocumentsButton } from '@constructor-studio/mfe-shared/documents/upload';
import { useProjectSettings } from '../../shared/useProjectSettings';

/** The Artifacts header's one button: Upload documents, where the documents' kit is installed. */
const ArtifactsActions: React.FC<{ projectId: string }> = ({ projectId }) => (
  <UploadDocumentsButton projectId={projectId} section="artifacts" />
);

/** A section's buttons in the project header, given the open project. */
const SECTION_ACTIONS: Partial<
  Record<ProjectSection, React.FC<{ projectId: string; projectName: string }>>
> = {
  artifacts: ArtifactsActions,
  specs: SpecsActions,
  sources: SourcesActions,
};

interface ImportWatchProps {
  projectId: string;
  orgId: string;
  workspaceId: string | null;
  artifactCount: number;
  sources: readonly ProjectSource[];
  artifactsRead: boolean;
}
const ImportWatch: React.FC<ImportWatchProps> = ({
  projectId,
  orgId,
  workspaceId,
  artifactCount,
  sources,
  artifactsRead,
}) => {
  const dispatch = useAppDispatch();
  const bridge = useMfeBridge();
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
    dispatch(landOnFirstImport());
    announceSection(bridge, 'artifacts');
    start();
  }, [isFirstImport, dispatch, start, bridge]);

  return null;
};

ImportWatch.displayName = 'ImportWatch';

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
      case 'artifacts':
        return <ArtifactsSection projectId={projectId} projectName={project.name} />;
      case 'specs':
        return <SpecsSection projectId={projectId} projectName={project.name} />;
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
      default:
        return <PlaceholderSection title={t(`section_${section}`)} note={t('no_source_yet')} />;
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
        />
      )}
      {body()}
    </ProjectPage>
  );
};

ProjectScreen.displayName = 'ProjectScreen';
