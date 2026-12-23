/**
 * Project › Sources' list, this kit's contribution to the anchor the project
 * frame draws under the section's header (`project.sources.list`): the
 * repositories with what this kit knows of them and syncs, the columns other
 * kits publish of them, the row menu and the refusals of a sync's cancel or
 * retry. The frame draws a plain list of the config's sources where this kit
 * is off.
 */

import React from 'react';
import { useOrganization, useWorkspace } from '@constructor-studio/mfe-shared';
import { SectionSkeleton } from '../screens/artifacts/SectionStates';
import { useSyncRefusals } from './hooks/useSyncRefusals';
import { SourcesTable } from './screens/SourcesTable';
import { SourcesContribution } from './SourcesContribution';
import { mfeApp } from './sourcesInit';

const SourcesList: React.FC<{ projectId: string }> = ({ projectId }) => {
  const { org, loading: orgLoading } = useOrganization();
  const { workspace, loading: workspaceLoading } = useWorkspace();
  useSyncRefusals(projectId);

  if (orgLoading || workspaceLoading) return <SectionSkeleton />;
  // The frame says there is no organization; the sources are read in one.
  if (!org) return null;
  return <SourcesTable projectId={projectId} orgId={org.id} workspaceId={workspace?.id ?? null} app={mfeApp} />;
};

SourcesList.displayName = 'SourcesList';

export const SourcesListRoot: React.FC = () => (
  <SourcesContribution fallback={<SectionSkeleton />}>
    {(projectId) => <SourcesList projectId={projectId} />}
  </SourcesContribution>
);

SourcesListRoot.displayName = 'SourcesListRoot';
