/**
 * The rules of Project › Shared with (the Vendor product kit), apart from
 * React: which of the vendor organization's snapshots are this product's,
 * the companies they went to, and what "Share with a company" proposes.
 *
 * A snapshot is the product's when its run names the project (`project_id`,
 * recorded since the tab publishes with it), or, for one published before or
 * from Organization › Vendor snapshots, when it names no project and its
 * source is one of the project's repositories through the same connection.
 */

import type { ProjectConfig, ProjectSource } from '@constructor-studio/mfe-shared';
import type { VendorSnapshot } from '../api/types';
import { newestFirst } from './snapshots';

/** The project's repositories a snapshot can be taken of: each with its connection and path. */
export function productRepositories(config: ProjectConfig | null | undefined): ProjectSource[] {
  const seen = new Set<string>();
  const out: ProjectSource[] = [];
  for (const s of config?.sources ?? []) {
    if (!s?.connection_id || !s.full_path) continue;
    const key = `${s.connection_id}/${normalized(s.full_path)}`;
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(s);
  }
  return out;
}

const normalized = (repository: string) => repository.trim().replace(/^\/+|\/+$/g, '').toLowerCase();

/** Whether `snapshot` was published from this product. */
export function isProductSnapshot(
  snapshot: VendorSnapshot,
  projectId: string,
  repositories: readonly ProjectSource[]
): boolean {
  if (snapshot.project_id) return snapshot.project_id === projectId;
  const source = normalized(snapshot.source_repository);
  return repositories.some(
    (r) => r.connection_id === snapshot.source_connection_id && normalized(r.full_path) === source
  );
}

/** One company repository this product is shared into. */
export interface SharedCompany {
  /** `tenant/connection/repository`: one row per company repository. */
  key: string;
  /** The company's organization. */
  targetTenant: string;
  /** The company's name as the latest snapshot recorded it. */
  company: string | null;
  targetConnectionId: string;
  targetRepository: string;
  /** The newest snapshot into it, whatever its state. */
  latest: VendorSnapshot;
  /** The newest one that succeeded: what the company has. */
  delivered: VendorSnapshot | null;
  /** How many snapshots went into it. */
  count: number;
}

/**
 * The company repositories the product's snapshots went into, the most
 * recently shared first.
 */
export function sharedCompanies(
  snapshots: readonly VendorSnapshot[],
  projectId: string,
  repositories: readonly ProjectSource[]
): SharedCompany[] {
  const byKey = new Map<string, SharedCompany>();
  for (const s of newestFirst(snapshots.filter((s) => isProductSnapshot(s, projectId, repositories)))) {
    const key = `${s.target_tenant}/${s.target_connection_id}/${normalized(s.target_repository)}`;
    const row = byKey.get(key);
    if (!row) {
      byKey.set(key, {
        key,
        targetTenant: s.target_tenant,
        company: s.company ?? null,
        targetConnectionId: s.target_connection_id,
        targetRepository: s.target_repository,
        latest: s,
        delivered: s.status === 'succeeded' ? s : null,
        count: 1,
      });
      continue;
    }
    row.count += 1;
    if (!row.delivered && s.status === 'succeeded') row.delivered = s;
  }
  return [...byKey.values()];
}

/**
 * "Share with a company" from a Vendor product project: the project's
 * repositories are the only sources, the run records the project, and a
 * company already shared with comes filled in.
 */
export interface ProductScope {
  projectId: string;
  repositories: ProjectSource[];
  /** The type's `default_ref`, when the project has one. */
  defaultRef?: string | null;
  /** The company repository to share into again, and the repository it had. */
  again?: {
    targetOrgId: string;
    targetConnectionId: string;
    targetRepository: string;
    sourceConnectionId: string;
    sourceRepository: string;
  };
}

/** The ref a repository of the product is shared at: the type's default ref, else its branch in Sources, else `main`. */
export function shareRef(repository: ProjectSource | null | undefined, defaultRef?: string | null): string {
  return defaultRef?.trim() || repository?.branch?.trim() || 'main';
}

/** `default_ref` of the project's object in the model (the Vendor product type's field), when it holds one. */
export function defaultRefOf(row: { value?: Record<string, unknown> } | null | undefined): string | null {
  const v = row?.value?.default_ref;
  return typeof v === 'string' && v.trim() ? v.trim() : null;
}
