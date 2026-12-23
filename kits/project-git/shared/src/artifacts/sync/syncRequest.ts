/**
 * Which of a project's sources a sync can be asked for, and which ones the
 * graph is still missing.
 */

// @cpt-algo:cpt-studiofrontend-algo-project-artifacts-sync-request:p2
// @cpt-dod:cpt-studiofrontend-dod-project-artifacts-syncable-providers:p1
// @cpt-algo:cpt-studiofrontend-algo-project-sources-sync-missing:p2
// @cpt-dod:cpt-studiofrontend-dod-project-sources-rows:p1
import type { ConnectionDto } from '@constructor-studio/mfe-shared';
import type { ProjectSource } from '@constructor-studio/mfe-shared';
import { ARTIFACT_NODE_TYPES, type ArtifactNodeDto } from '../artifactTypes';
import type { SyncRequest } from './syncEvents';

// TODO: take this from the gear once it says which drivers can sync.
/**
 * Bitbucket only lists repositories; a sync for one fails five times. A Gitea
 * source syncs its files (from its clone); issues and pull requests are not
 * read from Gitea yet.
 */
export const SYNCABLE_PROVIDERS: readonly string[] = ['github', 'gitlab', 'gitea'];

export type SyncPlan = Pick<SyncRequest, 'repos' | 'unsyncable'>;

export function syncPlan(
  sources: readonly ProjectSource[],
  connections: ReadonlyMap<string, ConnectionDto>
): SyncPlan {
  const plan: SyncPlan = { repos: [], unsyncable: [] };
  // @cpt-begin:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-1
  for (const source of sources) {
    // @cpt-begin:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-2
    const connection = connections.get(source.connection_id);
    // @cpt-end:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-2
    // @cpt-begin:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-3
    // @cpt-begin:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-4
    if (!connection) {
      plan.unsyncable.push({
        repo: source.full_path,
        reason: { kind: 'i18n', key: 'artifacts_reason_no_connection' },
      });
      continue;
    }
    // @cpt-end:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-3
    // @cpt-end:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-4
    // @cpt-begin:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-5
    // @cpt-begin:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-6
    if (!SYNCABLE_PROVIDERS.includes(connection.provider)) {
      plan.unsyncable.push({
        repo: source.full_path,
        reason: { kind: 'i18n', key: 'artifacts_reason_provider_cannot_sync' },
      });
      continue;
    }
    // @cpt-end:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-5
    // @cpt-end:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-6
    // @cpt-begin:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-7
    // @cpt-begin:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-8
    plan.repos.push({
      repo: source.full_path,
      provider: connection.provider,
      baseUrl: connection.base_url || undefined,
      secretRef: connection.secret_ref,
    });
    // @cpt-end:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-7
    // @cpt-end:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-8
  }
  // @cpt-end:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-1
  // @cpt-begin:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-9
  return plan;
  // @cpt-end:cpt-studiofrontend-algo-project-artifacts-sync-request:p2:inst-9
}

/** A provider's casing of a path need not match the one written in the config. */
export function pathKey(path: string): string {
  return path.toLowerCase();
}

export function repoNodeOf(
  nodes: readonly ArtifactNodeDto[],
  source: ProjectSource,
  connections: ReadonlyMap<string, ConnectionDto> | null
): ArtifactNodeDto | null {
  const path = pathKey(source.full_path);
  const connection = connections?.get(source.connection_id);
  let pathOnly: ArtifactNodeDto | null = null;
  for (const node of nodes) {
    if (node.type_id !== ARTIFACT_NODE_TYPES.repo) continue;
    if (pathKey(node.value.full_path ?? '') !== path) continue;
    if (connection && node.value.connector_id === connection.secret_ref) return node;
    if (!connection || node.value.connector_id === undefined) pathOnly ??= node;
  }
  return pathOnly;
}

export function unsyncedSources(
  sources: readonly ProjectSource[],
  nodes: readonly ArtifactNodeDto[],
  connections: ReadonlyMap<string, ConnectionDto>,
  lines: readonly { repo: string }[],
  requested: readonly string[]
): ProjectSource[] {
  // @cpt-begin:cpt-studiofrontend-algo-project-sources-sync-missing:p2:inst-6
  const inImport = lines.map((line) => line.repo);
  // @cpt-end:cpt-studiofrontend-algo-project-sources-sync-missing:p2:inst-6
  // @cpt-begin:cpt-studiofrontend-algo-project-sources-sync-missing:p2:inst-7
  const asked = new Set([...inImport, ...requested].map(pathKey));
  // @cpt-end:cpt-studiofrontend-algo-project-sources-sync-missing:p2:inst-7
  return sources.filter((source) => {
    // @cpt-begin:cpt-studiofrontend-algo-project-sources-sync-missing:p2:inst-5
    const inGraph = repoNodeOf(nodes, source, connections) !== null;
    // @cpt-end:cpt-studiofrontend-algo-project-sources-sync-missing:p2:inst-5
    return !inGraph && !asked.has(pathKey(source.full_path));
  });
}
