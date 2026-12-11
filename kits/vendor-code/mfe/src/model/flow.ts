/**
 * The Publish dialog as a picture (#1135): the vendor's repository → the
 * snapshot → the company's repository, each box's state worked out here from
 * what the person chose, what the connection checks answered and how the run
 * is going, apart from React.
 */

import type { RemoteRepoDto } from '@constructor-studio/mfe-shared';
import { refOk, repositoryName, repositoryOk, type SnapshotDraft } from './snapshots';

/** What the connection test (`POST /connections/{id}/test`) said of a connection. */
export type ConnectionCheck =
  | { kind: 'idle' }
  | { kind: 'checking' }
  | { kind: 'ok'; account: string | null }
  | { kind: 'failed'; reason: string };

export const CHECK_IDLE: ConnectionCheck = { kind: 'idle' };

/** Whether the company's repository is already there, as far as its connection lists it. */
export type TargetExists = 'unknown' | 'exists' | 'missing';

/** The branch a snapshot lands on, when that can be told. */
export type SnapshotBranch = 'main' | 'vendor';

/**
 * A missing repository is made empty and the snapshot is its `main`; one that
 * is there already has the company's `main`, so the snapshot goes on `vendor`
 * (kits/vendor-code/backend/vendor_code/snapshot.rs, "Which branch").
 */
export function snapshotBranch(exists: TargetExists): SnapshotBranch | null {
  return exists === 'missing' ? 'main' : exists === 'exists' ? 'vendor' : null;
}

/** Whether `repository` is among the connection's repositories (a search for its name). */
export function targetExists(repository: string, hits: readonly RemoteRepoDto[]): TargetExists {
  const wanted = repository.trim().replace(/^\/+|\/+$/g, '').toLowerCase();
  if (!wanted) return 'unknown';
  return hits.some((r) => r.full_path.toLowerCase() === wanted) ? 'exists' : 'missing';
}

/** The search a target existence check sends: the repository's name. */
export function existenceSearch(repository: string): string {
  return repositoryName(repository);
}

/** Where the run is, as the dialog draws it. */
export type RunView =
  | { kind: 'idle' }
  | { kind: 'sending' }
  | { kind: 'running'; progress: string | null }
  | { kind: 'done'; commit: string | null; branch: string | null; summary: string | null }
  | { kind: 'failed'; reason: string };

export type BoxId = 'source' | 'snapshot' | 'target';

/**
 * How a box looks: `empty` nothing chosen, `partial` some of it, `checking`
 * its connection is being tested, `ready` usable (green), `failed` not (red),
 * `active` the run is at this step, `done` the run got past it.
 */
export type BoxTone = 'empty' | 'partial' | 'checking' | 'ready' | 'failed' | 'active' | 'done';

export interface BoxView {
  tone: BoxTone;
  /** The server's words for a red box. */
  reason: string | null;
  /** A translation key for a red box the dialog itself found wrong. */
  problem: 'target_repository' | 'git_ref' | null;
}

export interface FlowView {
  source: BoxView;
  snapshot: BoxView;
  target: BoxView;
  /** Both sides green and nothing running: Publish may be pressed. */
  publishable: boolean;
}

export interface FlowInput {
  /** The draft as it will be sent (defaults filled in). */
  draft: SnapshotDraft;
  sourceCheck: ConnectionCheck;
  targetCheck: ConnectionCheck;
  run: RunView;
}

const box = (tone: BoxTone, reason: string | null = null, problem: BoxView['problem'] = null): BoxView => ({
  tone,
  reason,
  problem,
});

/** One side while it is being filled in. */
function sideBox(connectionChosen: boolean, check: ConnectionCheck, complete: boolean, problem: BoxView['problem']): BoxView {
  if (!connectionChosen) return box('empty');
  if (check.kind === 'failed') return box('failed', check.reason);
  if (problem) return box('failed', null, problem);
  if (check.kind === 'checking') return box('checking');
  return check.kind === 'ok' && complete ? box('ready') : box('partial');
}

/** The run's step, from its progress line (kits/vendor-code/backend/vendor_code/task.rs). */
export function runStep(progress: string | null): BoxId {
  const p = (progress ?? '').toLowerCase();
  if (p.startsWith('looking for') || p.startsWith('making')) return 'target';
  if (p.startsWith('publishing')) return 'snapshot';
  return 'source';
}

/** The box a run's error belongs to, from its words (task.rs, snapshot.rs). */
export function failedBox(reason: string): BoxId {
  const r = reason.toLowerCase();
  if (
    r.includes("vendor's connection") ||
    r.includes("vendor's repository") ||
    r.includes('is not a branch, tag or commit')
  ) {
    return 'source';
  }
  if (
    r.includes("company git's connection") ||
    r.includes("company's") ||
    r.includes('nor made') ||
    r.includes('pushing the snapshot')
  ) {
    return 'target';
  }
  return 'snapshot';
}

const ORDER: BoxId[] = ['source', 'target', 'snapshot'];

/** The three boxes and whether Publish is open. */
export function flowView({ draft, sourceCheck, targetCheck, run }: FlowInput): FlowView {
  if (run.kind === 'running' || run.kind === 'sending') {
    const step = run.kind === 'sending' ? 'source' : runStep(run.progress);
    const at = ORDER.indexOf(step);
    const tone = (id: BoxId): BoxView => {
      const i = ORDER.indexOf(id);
      return box(i < at ? 'done' : i === at ? 'active' : 'ready');
    };
    return { source: tone('source'), snapshot: tone('snapshot'), target: tone('target'), publishable: false };
  }
  if (run.kind === 'done') {
    return { source: box('done'), snapshot: box('done'), target: box('done'), publishable: false };
  }
  if (run.kind === 'failed') {
    const where = failedBox(run.reason);
    const tone = (id: BoxId): BoxView => (id === where ? box('failed', run.reason) : box('ready'));
    return { source: tone('source'), snapshot: tone('snapshot'), target: tone('target'), publishable: false };
  }

  const refProblem = draft.sourceRepository && draft.gitRef.trim() && !refOk(draft.gitRef) ? 'git_ref' : null;
  const source = sideBox(
    !!draft.sourceConnectionId,
    sourceCheck,
    repositoryOk(draft.sourceRepository) && refOk(draft.gitRef),
    refProblem
  );
  const repoProblem = draft.targetRepository.trim() && !repositoryOk(draft.targetRepository) ? 'target_repository' : null;
  const target = sideBox(
    !!(draft.targetOrgId && draft.targetConnectionId),
    targetCheck,
    repositoryOk(draft.targetRepository),
    repoProblem
  );
  const publishable = source.tone === 'ready' && target.tone === 'ready';
  const snapshot = publishable
    ? box('ready')
    : draft.sourceRepository || draft.targetRepository
      ? box('partial')
      : box('empty');
  return { source, snapshot, target, publishable };
}
