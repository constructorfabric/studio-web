/**
 * The rules of Organization › Vendor snapshots, apart from React: which
 * connections can carry a snapshot, the defaults the dialog proposes, the
 * request it sends, and how a snapshot reads in the list.
 */

import type { ConnectionDto, RemoteRepoDto, Tenant } from '@constructor-studio/mfe-shared';
import type { PublishSnapshotBody, SnapshotStatus, VendorSnapshot } from '../api/types';

/** The providers a snapshot is read from and pushed to. */
export const GIT_PROVIDERS = ['github', 'gitlab', 'gitea'] as const;

/** The platform's root tenant: a caller at home there is the platform administrator (ADR-0011). */
export const PLATFORM_ROOT_TENANT_ID = '00000000-0000-0000-0000-000000000001';

/** The owner a company's repository goes under when nothing better is known. */
export const DEFAULT_OWNER = 'glasshouse';

/** The Git connections among `connections`, by label. */
export function gitConnections(connections: readonly ConnectionDto[]): ConnectionDto[] {
  return connections
    .filter((c) => (GIT_PROVIDERS as readonly string[]).includes(c.provider))
    .sort((a, b) => (a.label || a.provider).localeCompare(b.label || b.provider));
}

/** `group/sub/name` → `name`. */
export function repositoryName(repository: string): string {
  const parts = repository.trim().replace(/^\/+|\/+$/g, '').split('/');
  return parts[parts.length - 1] ?? '';
}

/** `group/sub/name` → `group/sub`; empty for a bare name. */
export function repositoryOwner(repository: string): string {
  const r = repository.trim().replace(/^\/+|\/+$/g, '');
  const at = r.lastIndexOf('/');
  return at < 0 ? '' : r.slice(0, at);
}

/**
 * The owner a company's repository goes under: the organization the target
 * connection's repositories already live in (the most common owner that is
 * not the connection's own account), else {@link DEFAULT_OWNER}.
 */
export function defaultOwner(repos: readonly RemoteRepoDto[], account: string): string {
  const counts = new Map<string, number>();
  for (const repo of repos) {
    const owner = repositoryOwner(repo.full_path);
    if (!owner || owner.toLowerCase() === account.trim().toLowerCase()) continue;
    counts.set(owner, (counts.get(owner) ?? 0) + 1);
  }
  let best = '';
  let most = 0;
  for (const [owner, n] of counts) {
    if (n > most || (n === most && owner < best)) {
      best = owner;
      most = n;
    }
  }
  return best || DEFAULT_OWNER;
}

/** The company's repository the dialog proposes: `<owner>/<source name>`. */
export function defaultTargetRepository(owner: string, sourceRepository: string): string {
  const name = repositoryName(sourceRepository);
  return name ? `${owner || DEFAULT_OWNER}/${name}` : '';
}

/** "learn" → "Learn": the label the backend would take too. */
export function defaultLabel(sourceRepository: string): string {
  const name = repositoryName(sourceRepository);
  return name ? name.charAt(0).toUpperCase() + name.slice(1) : '';
}

/** A repository path the backend takes: `owner/name` or a group path of any depth. */
export function repositoryOk(repository: string): boolean {
  const r = repository.trim().replace(/^\/+|\/+$/g, '');
  return (
    r.includes('/') &&
    r
      .split('/')
      .every((s) => s !== '' && s !== '.' && s !== '..' && !s.startsWith('-') && /^[A-Za-z0-9._-]+$/.test(s))
  );
}

/** A branch, tag or commit the backend takes. */
export function refOk(ref: string): boolean {
  const r = ref.trim();
  return r !== '' && r.length <= 200 && !r.startsWith('-') && !r.includes('..') && /^[A-Za-z0-9/._+-]+$/.test(r);
}

/** What the dialog holds. */
export interface SnapshotDraft {
  sourceConnectionId: string;
  sourceRepository: string;
  gitRef: string;
  targetOrgId: string;
  targetConnectionId: string;
  targetRepository: string;
  label: string;
  company: string;
  private: boolean;
}

export const EMPTY_DRAFT: SnapshotDraft = {
  sourceConnectionId: '',
  sourceRepository: '',
  gitRef: '',
  targetOrgId: '',
  targetConnectionId: '',
  targetRepository: '',
  label: '',
  company: '',
  private: true,
};

/** Which field stops the draft from being sent, first one first; null when it can go. */
export type DraftProblem =
  | 'source_connection'
  | 'source_repository'
  | 'git_ref'
  | 'target_org'
  | 'target_connection'
  | 'target_repository';

export function draftProblem(d: SnapshotDraft): DraftProblem | null {
  if (!d.sourceConnectionId) return 'source_connection';
  if (!repositoryOk(d.sourceRepository)) return 'source_repository';
  if (!refOk(d.gitRef)) return 'git_ref';
  if (!d.targetOrgId) return 'target_org';
  if (!d.targetConnectionId) return 'target_connection';
  if (!repositoryOk(d.targetRepository)) return 'target_repository';
  return null;
}

/**
 * The request a draft is sent as: the source in `sourceOrgId`, the target in
 * the company's organization, and the Vendor product project it is published
 * from, when it is.
 */
export function publishBody(d: SnapshotDraft, sourceOrgId: string, projectId?: string): PublishSnapshotBody {
  const label = d.label.trim();
  const company = d.company.trim();
  return {
    source: {
      connection_id: d.sourceConnectionId,
      tenant: sourceOrgId,
      repository: d.sourceRepository.trim().replace(/^\/+|\/+$/g, ''),
    },
    git_ref: d.gitRef.trim(),
    target: {
      connection_id: d.targetConnectionId,
      tenant: d.targetOrgId,
      repository: d.targetRepository.trim().replace(/^\/+|\/+$/g, ''),
    },
    ...(label ? { label } : {}),
    ...(company ? { company } : {}),
    private: d.private,
    ...(projectId ? { project_id: projectId } : {}),
  };
}

/**
 * The organizations a caller may publish into: every organization for the
 * platform administrator, else the ones they are a member of. Sorted by name,
 * each once.
 */
export function organizationChoices(tenants: readonly (Tenant | null | undefined)[]): Tenant[] {
  const seen = new Set<string>();
  const out: Tenant[] = [];
  for (const t of tenants) {
    if (!t || seen.has(t.id)) continue;
    seen.add(t.id);
    out.push(t);
  }
  return out.sort((a, b) => a.name.localeCompare(b.name));
}

/** The web address of a repository behind a connection: its API host made the site's. */
export function repositoryUrl(baseUrl: string, repository: string): string | null {
  const base = baseUrl.trim().replace(/\/+$/, '');
  if (!/^https?:\/\//i.test(base) || !repository) return null;
  const site = base
    .replace(/^(https?:\/\/)api\.github\.com$/i, '$1github.com')
    .replace(/\/api\/v\d+$/i, '')
    .replace(/\/api$/i, '');
  return `${site}/${repository.replace(/^\/+/, '')}`;
}

/** A commit as a person reads it. */
export function shortCommit(commit: string | null | undefined): string {
  return commit ? commit.slice(0, 12) : '';
}

/** Whether a run has stopped changing. */
export function isSettled(status: string): boolean {
  return status === 'succeeded' || status === 'failed' || status === 'cancelled';
}

/** The badge a status is drawn with. */
export function statusVariant(status: SnapshotStatus | string): 'success' | 'danger' | 'info' | 'outline' | 'secondary' {
  switch (status) {
    case 'succeeded':
      return 'success';
    case 'failed':
      return 'danger';
    case 'running':
      return 'info';
    case 'cancelled':
      return 'outline';
    default:
      return 'secondary';
  }
}

/** The list newest first, whatever order it came in. */
export function newestFirst(items: readonly VendorSnapshot[]): VendorSnapshot[] {
  return [...items].sort((a, b) => (a.created_at < b.created_at ? 1 : a.created_at > b.created_at ? -1 : 0));
}
