/**
 * What the project frame and the Artifacts tab, `project-git`'s, both read of
 * a project's artifact graph (studio-artifact-ingest): its repositories' nodes
 * and its count beside its sources. Server state, on the host's one query
 * cache: every realm's read is the same entry. Its own entry,
 * `@constructor-studio/project-git-shared/artifacts/read`.
 */

import { useMemo } from 'react';
import { apiRegistry, useApiQuery } from '@gears-frontx/react';
import type { ProjectSource } from '@constructor-studio/mfe-shared';
import { useProjectConfig } from '@constructor-studio/mfe-shared';
import { ArtifactIngestApiService, type NodesParams } from './ArtifactIngestApiService';
import { ARTIFACT_REPO_TYPE } from './artifactTypes';

const REPOSITORY_CEILING = 200;

/** The project's repositories; with `orgId`, through the query where the organization has moved. */
export function repositoryNodesParams(projectId: string, orgId?: string | null): NodesParams {
  const params: NodesParams = { scope: projectId, type: ARTIFACT_REPO_TYPE, limit: REPOSITORY_CEILING };
  if (orgId) params.orgId = orgId;
  return params;
}

export interface ArtifactCountView {
  total: number;
  sources: ProjectSource[];
  loading: boolean;
  failed: boolean;
}

/** The project's artifact count (one node read), and the sources its config lists. */
export function useArtifactCount(projectId: string): ArtifactCountView {
  const ingest = apiRegistry.getService(ArtifactIngestApiService);
  const { data, isLoading, isError } = useApiQuery(
    ingest.nodes({ scope: projectId, limit: 1 })
  );
  const { config, loading: configLoading, failed: configFailed } = useProjectConfig(projectId);
  const sources = useMemo(() => config?.sources ?? [], [config]);

  return {
    total: data?.total ?? 0,
    sources,
    loading: isLoading || configLoading,
    failed: isError || configFailed,
  };
}
