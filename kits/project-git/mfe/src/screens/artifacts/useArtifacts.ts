import {
  useSharedProjectDocuments,
  type ProjectSource,
  type SharedDocument,
} from '@constructor-studio/mfe-shared';
import { useCallback, useEffect, useMemo, useRef } from 'react';
import { apiRegistry, useApiQuery, useQueryCache } from '@gears-frontx/react';
import { ArtifactIngestApiService, type NodesParams } from '@constructor-studio/project-git-shared/artifacts';
import { repositoryNodesParams, useArtifactCount } from '@constructor-studio/project-git-shared/artifacts/read';
import { ARTIFACT_NODE_TYPES, type ArtifactKind } from '@constructor-studio/project-git-shared/artifacts/types';
import {
  artifactPage,
  buildArtifactRows,
  buildRepositories,
  studioDocumentRow,
  type ArtifactRepository,
  type ArtifactRow,
} from '../../model/artifact';
import { useProjectImport } from '@constructor-studio/project-git-shared/artifacts/sync';

/** What the Artifacts grid asks for: its repository and type filters and its search. */
export interface ArtifactsQuery {
  repo: string | null;
  kind: ArtifactKind | null;
  search: string;
}

/** One page of the list: the project's own Studio documents first, then the gear's nodes. */
export interface ArtifactsPage {
  rows: ArtifactRow[];
  total: number;
}

/**
 * The page of the list at `offset`, `limit` rows long (#1076: the grid's
 * `load`). The project's own Studio documents come first. They have no
 * repository and no kind, so either filter hides them; the search matches
 * their title. The gear sorts its nodes newest first; nothing else sorts.
 */
export async function readArtifactsPage(
  projectId: string,
  own: readonly SharedDocument[],
  repoNames: ReadonlyMap<string, string>,
  query: ArtifactsQuery,
  offset: number,
  limit: number,
  signal?: AbortSignal
): Promise<ArtifactsPage> {
  const search = query.search.trim();
  const needle = search.toLowerCase();
  const documents =
    query.repo || query.kind ? [] : own.filter((document) => document.title.toLowerCase().includes(needle));
  const split = artifactPage(documents, offset, limit);
  const page = await apiRegistry
    .getService(ArtifactIngestApiService)
    .nodes({
      scope: projectId,
      sort: 'updated',
      // At least one row, so a page of documents alone still learns the gear's total.
      limit: Math.max(1, split.graphLimit),
      offset: split.graphOffset,
      repo: query.repo ?? undefined,
      type: query.kind ? ARTIFACT_NODE_TYPES[query.kind] : undefined,
      q: search || undefined,
    })
    .fetch({ signal, staleTime: 0 });
  return {
    rows: [
      ...split.docRows.map(studioDocumentRow),
      ...buildArtifactRows(page.nodes, repoNames).slice(0, split.graphLimit),
    ],
    total: page.total + documents.length,
  };
}

export interface ArtifactsView {
  projectTotal: number;
  repositoryTotal: number | null;
  repositoryTotalFailed: boolean;
  repositories: ArtifactRepository[];
  /** Each repository's name by its id, for the rows' Repository column. */
  repoNames: ReadonlyMap<string, string>;
  /** The project's own documents, as a kit shares them, listed before the gear's nodes. */
  own: readonly SharedDocument[];
  /** Opens one of them where the kit that shares them shows it; null when none does. */
  openDocument: ((document: SharedDocument) => void) | null;
  sources: ProjectSource[];
  /** Nothing to show yet: the repositories, the count or the documents. */
  loading: boolean;
  failed: boolean;
  /** Reads the counts and the repositories again, and the list's page through `onRefresh`. */
  refetch: () => void;
}

const NO_DOCUMENTS: readonly SharedDocument[] = [];

/** The stored count grows once per flushed chunk; it re-reads the artifacts at most this often. */
const STORED_REFRESH_MS = 2_000;

// @cpt-begin:cpt-studiofrontend-algo-project-artifacts-sync:p2:inst-11
/** Re-reads when a run starts, since the gear writes its repository's node then, when one settles, and when the stored count grows. */
function useImportRefresh(projectId: string, refetch: () => void): void {
  const importState = useProjectImport(projectId);
  const stored = importState.repos.reduce((sum, repo) => sum + repo.stored, 0);
  const statuses = importState.repos.map((repo) => repo.status).join();
  const watching = importState.phase === 'running';
  const seen = useRef<{ stored: number; statuses: string } | null>(null);
  const pending = useRef<ReturnType<typeof setTimeout> | null>(null);
  const latest = useRef(refetch);

  useEffect(() => {
    latest.current = refetch;
  }, [refetch]);

  useEffect(
    () => () => {
      if (pending.current) clearTimeout(pending.current);
      pending.current = null;
    },
    []
  );

  useEffect(() => {
    const last = seen.current;
    if (last?.stored === stored && last.statuses === statuses) return;
    seen.current = { stored, statuses };
    if (!last && stored === 0 && !watching) return;
    if (last?.statuses === statuses) {
      pending.current ??= setTimeout(() => {
        pending.current = null;
        latest.current();
      }, STORED_REFRESH_MS);
      return;
    }
    if (pending.current) clearTimeout(pending.current);
    pending.current = null;
    refetch();
  }, [stored, statuses, watching, refetch]);
}
// @cpt-end:cpt-studiofrontend-algo-project-artifacts-sync:p2:inst-11

// @cpt-dod:cpt-studiofrontend-dod-project-artifacts-counters:p1
// @cpt-dod:cpt-studiofrontend-dod-project-artifacts-page:p1
/**
 * What the Artifacts tab shows beside its list: the counts, the repositories,
 * the project's own documents. The list's pages are the grid's to read
 * (`readArtifactsPage`); `onRefresh` asks it for its page again whenever the
 * counts are read again, so an import keeps both in step.
 */
export function useArtifacts(
  projectId: string,
  repo: string | null,
  onRefresh: () => void,
  orgId: string | null = null
): ArtifactsView {
  const ingest = apiRegistry.getService(ArtifactIngestApiService);
  const cache = useQueryCache();
  const shared = useSharedProjectDocuments(projectId);
  const own = shared?.documents ?? NO_DOCUMENTS;

  const repositoryParams = useMemo(() => repositoryNodesParams(projectId, orgId), [projectId, orgId]);
  const repositoryNodes = useApiQuery(ingest.nodes(repositoryParams));
  const scope = useArtifactCount(projectId);

  const repositoryTotalParams = useMemo<NodesParams>(
    () => (repo ? { scope: projectId, repo, limit: 1 } : { scope: projectId, limit: 1 }),
    [projectId, repo]
  );
  const repositoryTotalNodes = useApiQuery(ingest.nodes(repositoryTotalParams));

  const repositories = useMemo(
    () => buildRepositories(repositoryNodes.data?.nodes ?? []),
    [repositoryNodes.data]
  );
  const repoNames = useMemo(
    () => new Map(repositories.map((repository) => [repository.id, repository.name])),
    [repositories]
  );

  const refresh = useRef(onRefresh);
  useEffect(() => {
    refresh.current = onRefresh;
  }, [onRefresh]);

  const refetch = useCallback(() => {
    void cache.invalidate(ingest.nodes(repositoryParams));
    void cache.invalidate(ingest.nodes({ scope: projectId, limit: 1 }));
    void cache.invalidate(ingest.nodes(repositoryTotalParams));
    refresh.current();
  }, [cache, ingest, repositoryParams, projectId, repositoryTotalParams]);

  useImportRefresh(projectId, refetch);

  return {
    projectTotal: scope.total + own.length,
    repositoryTotal: repo && repositoryTotalNodes.data ? repositoryTotalNodes.data.total : null,
    repositoryTotalFailed: repo !== null && repositoryTotalNodes.isError,
    repositories,
    repoNames,
    own,
    openDocument: shared?.open ?? null,
    sources: scope.sources,
    loading: repositoryNodes.isLoading || scope.loading || shared?.loading === true,
    failed: repositoryNodes.isError || scope.failed,
    refetch,
  };
}
