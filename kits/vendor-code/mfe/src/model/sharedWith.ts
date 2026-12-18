/**
 * The rules of Project › Shared with (any project of a vendor organization,
 * ADR-0086 Amendment 1), apart from React: a project is shared as a whole
 * with one company organization, every repository of its Sources into the
 * company's Git space as one version.
 *
 * - The dialog starts from the gear's proposal (`GET share-plan`): a row per
 *   repository with the company repository it goes to. A person may rename a
 *   row or change its ref; only the rows changed are sent, so a repository the
 *   dialog never saw is still shared as proposed.
 * - The list shows one entry per company: the share's state, the company's
 *   project once made, and the newest version's row per repository.
 */

import type { ProjectConfig, ProjectSource } from '@constructor-studio/mfe-shared';
import type { ProjectShare, ShareCopiedPart, SharePlan, SharePlanRow, ShareProjectBody } from '../api/types';
import { refOk } from './snapshots';

/** The project's repositories with a connection, each once, in Sources' order. */
export function productRepositories(config: ProjectConfig | null | undefined): ProjectSource[] {
  const seen = new Set<string>();
  const out: ProjectSource[] = [];
  for (const s of config?.sources ?? []) {
    if (!s?.connection_id || !s.full_path) continue;
    const key = normalized(s.full_path);
    if (seen.has(key)) continue;
    seen.add(key);
    out.push(s);
  }
  return out;
}

const normalized = (repository: string) => repository.trim().replace(/^\/+|\/+$/g, '').toLowerCase();

/** What a person changed in one row of the dialog, by the vendor repository's path. */
export interface RowEdit {
  name?: string;
  gitRef?: string;
}

export type RowEdits = Readonly<Record<string, RowEdit>>;

/** A row as it will be sent: the person's change over the proposal. */
export interface RowView {
  fullPath: string;
  name: string;
  gitRef: string;
  /** `<space owner>/<name>`, when the company has a Git space. */
  target: string | null;
  problem: RowProblem | null;
}

export type RowProblem = 'name' | 'duplicate' | 'ref';

/** A repository's name in a Git space: one path segment, as the gear checks it. */
export function nameOk(name: string): boolean {
  const n = name.trim();
  return n.length > 0 && n.length <= 100 && !/^[-.]/.test(n) && /^[A-Za-z0-9._-]+$/.test(n);
}

/** The rows of the plan with the person's changes, each with what is wrong with it. */
export function rowViews(plan: SharePlan, edits: RowEdits): RowView[] {
  const owner = plan.git_space_owner?.replace(/^\/+|\/+$/g, '') || null;
  const base = plan.rows.map((r: SharePlanRow) => {
    const e = edits[r.full_path] ?? {};
    const name = (e.name ?? r.name).trim();
    const gitRef = (e.gitRef ?? r.git_ref).trim();
    return { fullPath: r.full_path, name, gitRef, target: owner ? `${owner}/${name}` : null };
  });
  const counts = new Map<string, number>();
  for (const r of base) counts.set(r.name.toLowerCase(), (counts.get(r.name.toLowerCase()) ?? 0) + 1);
  return base.map((r) => ({
    ...r,
    problem: !nameOk(r.name)
      ? 'name'
      : (counts.get(r.name.toLowerCase()) ?? 0) > 1
        ? 'duplicate'
        : !refOk(r.gitRef)
          ? 'ref'
          : null,
  }));
}

/** The dialog's other choices. */
export interface ShareOptions {
  artifacts: readonly string[];
  private: boolean;
  productName: string;
}

/** The options a plan starts with: the live share's, else every artifact offered off, private on. */
export function planOptions(plan: SharePlan): ShareOptions {
  return {
    artifacts: plan.selected.filter((k) => plan.offered.includes(k)),
    private: plan.private,
    productName: plan.product_name ?? '',
  };
}

/** `POST /project-shares`: the project, the company, and only the rows that differ from the plan. */
export function shareProjectBody(
  plan: SharePlan,
  edits: RowEdits,
  options: ShareOptions,
): ShareProjectBody {
  const views = rowViews(plan, edits);
  const repositories = plan.rows.flatMap((r, i) => {
    const v = views[i];
    const name = v.name !== r.name ? v.name : undefined;
    const gitRef = v.gitRef !== r.git_ref ? v.gitRef : undefined;
    if (name === undefined && gitRef === undefined) return [];
    return [{ full_path: r.full_path, ...(name !== undefined ? { name } : {}), ...(gitRef !== undefined ? { git_ref: gitRef } : {}) }];
  });
  const productName = options.productName.trim();
  return {
    project_id: plan.project_id,
    company_organization_id: plan.company_organization_id,
    ...(repositories.length ? { repositories } : {}),
    artifacts: options.artifacts.filter((k) => plan.offered.includes(k)),
    private: options.private,
    ...(productName ? { product_name: productName } : {}),
  };
}

/** Whether the dialog may send: rows to share and nothing wrong with any. */
export function shareable(plan: SharePlan | null, edits: RowEdits): boolean {
  if (!plan || plan.rows.length === 0 || !plan.git_space_owner) return false;
  return rowViews(plan, edits).every((r) => r.problem === null);
}

/** One repository of a company's entry: what the newest version did with it. */
export interface ShareRepositoryRow {
  source: string;
  target: string | null;
  /** `copying` | `copied` | `failed`, or `none` before any version copied it. */
  state: string;
  commit: string | null;
  branch: string | null;
  error: string | null;
}

/**
 * A share's repositories as its entry lists them: the newest version's, in
 * its order; a repository selected since, not yet in a version, after them.
 */
export function shareRepositories(share: ProjectShare): ShareRepositoryRow[] {
  const copied = (share.newest_version?.parts ?? []).filter((p: ShareCopiedPart) => p.kind === 'repository');
  const rows: ShareRepositoryRow[] = copied.map((p) => ({
    source: p.source_repository ?? '',
    target: p.target_repository ?? null,
    state: p.state || 'copying',
    commit: p.commit ?? null,
    branch: p.branch ?? null,
    error: p.error ?? null,
  }));
  for (const part of share.parts) {
    if (part.kind !== 'repository' || !part.repository) continue;
    if (rows.some((r) => normalized(r.source) === normalized(part.repository ?? ''))) continue;
    rows.push({ source: part.repository, target: null, state: 'none', commit: null, branch: null, error: null });
  }
  return rows;
}

/** The project's shares, one entry per company: the newest share with each, live ones first. */
export function companyShares(shares: readonly ProjectShare[]): ProjectShare[] {
  const live = (s: ProjectShare) => s.state === 'invited' || s.state === 'accepted';
  const byCompany = new Map<string, ProjectShare>();
  for (const s of shares) {
    const have = byCompany.get(s.company_organization_id);
    if (
      !have ||
      (live(s) && !live(have)) ||
      (live(s) === live(have) && s.invited_at > have.invited_at)
    ) {
      byCompany.set(s.company_organization_id, s);
    }
  }
  return [...byCompany.values()].sort((a, b) => b.updated_at.localeCompare(a.updated_at));
}

/** Badge variants. */
export function shareStateVariant(state: string): 'success' | 'danger' | 'info' | 'outline' | 'secondary' {
  switch (state) {
    case 'accepted':
      return 'success';
    case 'invited':
      return 'info';
    case 'declined':
    case 'revoked':
      return 'secondary';
    default:
      return 'outline';
  }
}

export function partStateVariant(state: string): 'success' | 'danger' | 'info' | 'outline' | 'secondary' {
  switch (state) {
    case 'copied':
    case 'published':
      return 'success';
    case 'failed':
      return 'danger';
    case 'copying':
    case 'publishing':
      return 'info';
    default:
      return 'outline';
  }
}

/** Whether an entry is still being copied: the list reads again until it is not. */
export function anyPublishing(shares: readonly ProjectShare[]): boolean {
  return shares.some((s) => s.newest_version?.state === 'publishing');
}
