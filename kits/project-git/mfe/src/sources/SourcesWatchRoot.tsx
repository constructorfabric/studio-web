/**
 * This kit's watch over the open project, its contribution to the anchor
 * every section of the project frame draws and that shows nothing
 * (`project.frame`; the frame leaves it out of an archived project, which
 * nothing is imported or synced into). It starts a project's first import,
 * and brings the person to where its rows arrive, the tab that claims the
 * first import (`presentation.landing`), only from Overview, where a project
 * opens: a section the person chose is left alone. It syncs a source the
 * config names and the sync has not seen, such as one Connect source just
 * attached.
 */

import React, { useEffect, useRef } from 'react';
import { useMfeBridge, useSharedProperty } from '@gears-frontx/react';
import {
  STUDIO_SHARED_PROPERTY_CONTEXT_SECTION,
  openScreen,
  useLandingRoute,
  useOrganization,
  useWorkspace,
  type ProjectSource,
} from '@constructor-studio/mfe-shared';
import { useArtifactCount } from '@constructor-studio/project-git-shared/artifacts/read';
import { useArtifactImport } from '@constructor-studio/project-git-shared/artifacts/sync';
import { useSourcesSync } from './hooks/useSourcesSync';
import { SourcesContribution } from './SourcesContribution';

interface WatchProps {
  projectId: string;
  orgId: string;
  workspaceId: string | null;
  artifactCount: number;
  sources: readonly ProjectSource[];
  artifactsRead: boolean;
  section: string | null;
}

const ImportWatch: React.FC<WatchProps> = ({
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

const Watch: React.FC<{ projectId: string }> = ({ projectId }) => {
  const published = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_SECTION);
  const section = typeof published === 'string' ? published : null;
  const { org } = useOrganization();
  const { workspace, loading: workspaceLoading } = useWorkspace();
  const { total, sources, loading, failed } = useArtifactCount(projectId);
  if (!org || workspaceLoading) return null;
  return (
    <ImportWatch
      projectId={projectId}
      orgId={org.id}
      workspaceId={workspace?.id ?? null}
      artifactCount={total}
      sources={sources}
      artifactsRead={!loading && !failed}
      section={section}
    />
  );
};

Watch.displayName = 'Watch';

export const SourcesWatchRoot: React.FC = () => (
  <SourcesContribution>{(projectId) => <Watch projectId={projectId} />}</SourcesContribution>
);

SourcesWatchRoot.displayName = 'SourcesWatchRoot';
