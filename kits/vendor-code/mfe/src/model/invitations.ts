/**
 * The rules of the company's "Invitations from vendors" block (ADR-0086 §5),
 * apart from React. The block sits in the Inbox, on Organization › Workspaces
 * and above a workspace's project list (the shell's
 * `organization.inbox.content`, `organization.workspaces.content` and
 * `workspace.projects.content` slots; Amendment 4): a vendor shares a project
 * with this organization, and an owner accepts or declines it there, with or
 * without a workspace.
 *
 * - The list is the gear's (`GET /studio-vendor-code/v1/share-invitations`):
 *   every share the organization received, newest first, read page by page.
 *   The block shows the ones waiting for an answer, and the ones answered
 *   from it while it is on screen, so the person sees what their answer came
 *   to.
 * - Only the organization's owners may read it. Anybody else is refused, and
 *   the block shows nothing for them: not an error.
 * - A refusal is shown in the person's language when the gear names a reason
 *   the block knows, else in the gear's own words.
 * - An accepted share's project goes to the vendor's workspace in the company
 *   (ADR-0086 Amendment 3). The gear says which one that is
 *   (`GET …/shares/{id}/workspace`): when the company has one, Accept says
 *   where the project goes and accepts at once; when it has none, Accept asks
 *   first, proposing a new workspace named after the vendor in the person's
 *   language, or one the company has.
 */

import {
  errorMessage,
  isNotFound,
  parseProblemDetails,
  refusalReason,
  refusalText,
  responseStatus,
} from '@constructor-studio/mfe-shared';
import type {
  AcceptShareBody,
  ProjectShare,
  ProjectShareList,
  SharePart,
  ShareWorkspace,
  ShareWorkspacePlan,
} from '../api/types';

/** The gear's reason for a refusal, and its words. */
export interface Refusal {
  /** `NOT_AN_OWNER`, `SHARE_ANSWERED`, `SHARE_REVOKED`, …; null when the gear named none. */
  code: string | null;
  text: string;
}

/**
 * What an answer given from the block came to. An accept says the workspace
 * the project goes to and, when it was not made now, why.
 */
export type Answer =
  | { kind: 'accepted'; workspace?: ShareWorkspace | null; projectError?: string | null }
  | { kind: 'declined' }
  | { kind: 'refused'; refusal: Refusal };

/** The answers given from the block, by share id. */
export type Answers = Readonly<Record<string, Answer>>;

/** The refusals the block words itself, each with its text's key. */
export const REFUSAL_KEYS: Readonly<Record<string, string>> = {
  NOT_AN_OWNER: 'invitation_refused_not_owner',
  SHARE_ANSWERED: 'invitation_refused_answered',
  SHARE_REVOKED: 'invitation_refused_revoked',
};

/** Reads a page of the received shares from `offset`, newest first. */
export type ReadReceived = (offset: number) => Promise<ProjectShareList | null | undefined>;

/**
 * Every share the organization received, a page at a time: an invitation
 * older than a page of answered shares still waits for its answer.
 */
export async function readReceived(read: ReadReceived): Promise<ProjectShare[]> {
  const all: ProjectShare[] = [];
  for (;;) {
    const list = await read(all.length);
    const items = list?.items ?? [];
    all.push(...items);
    if (items.length === 0 || all.length >= (list?.total ?? 0)) return all;
  }
}

/** The shares the block lists: those waiting for an answer, and those answered from it. */
export function shownInvitations(shares: readonly ProjectShare[], answers: Answers): ProjectShare[] {
  return shares.filter((s) => s.state === 'invited' || Object.prototype.hasOwnProperty.call(answers, s.id));
}

/** Whether the share may still be answered from the block. */
export function answerable(share: ProjectShare, answer: Answer | undefined): boolean {
  return share.state === 'invited' && answer?.kind !== 'accepted' && answer?.kind !== 'declined';
}

/**
 * The state an entry shows: the share's, or the answer given from the block
 * while the list has not been read again since.
 */
export function shownState(share: ProjectShare, answer: Answer | undefined): string {
  if (share.state !== 'invited') return share.state;
  if (answer?.kind === 'accepted') return 'accepted';
  if (answer?.kind === 'declined') return 'declined';
  return share.state;
}

/** The kinds of the parts a share offers: how many repositories, then the other kinds in order. */
export interface PartsSummary {
  repositories: number;
  others: string[];
}

export function partsSummary(parts: readonly SharePart[]): PartsSummary {
  let repositories = 0;
  const others: string[] = [];
  for (const p of parts) {
    if (p.kind === 'repository') repositories += 1;
    else if (p.kind && !others.includes(p.kind)) others.push(p.kind);
  }
  return { repositories, others };
}

/**
 * What an accepted share's entry says of the company's project: `made` once
 * the gear named it (its creation may still be running), `after_version`
 * while the vendor has published no version, `not_made` when a version was
 * published and no project was named (the gear makes it with the next one).
 * Null for a share that is not accepted.
 */
export type ProjectNote = 'made' | 'after_version' | 'not_made';

export function projectNote(share: ProjectShare): ProjectNote | null {
  if (share.state !== 'accepted') return null;
  if (share.linked_project_id) return 'made';
  return share.latest_version == null ? 'after_version' : 'not_made';
}

/**
 * Whether the block waits for a project to show in the list: a share it
 * accepted whose project the gear is making, or will name on the next read.
 * While it does, a run's ending reads the list and the invitations again.
 */
export function awaitingProject(shares: readonly ProjectShare[], answers: Answers): boolean {
  return shares.some((s) => answers[s.id]?.kind === 'accepted' && projectNote(s) !== 'after_version');
}

/**
 * Why the company's project did not open: `not_yet` only when its read says
 * there is no such project yet (404: its creation run is still going); any
 * other failure (`unread`, with the gear's words) says nothing about it, and
 * Open may be tried again.
 */
export type OpenMiss = { kind: 'not_yet' } | { kind: 'unread'; reason: string };

export function openMissOf(error: unknown): OpenMiss {
  if (isNotFound(error)) return { kind: 'not_yet' };
  return { kind: 'unread', reason: refusalText(error) ?? errorMessage(error) };
}

/** The workspaces the accepts given from the block sent a project to: their lists gain it. */
export function acceptedInto(answers: Answers): string[] {
  return Object.values(answers).flatMap((a) => (a.kind === 'accepted' && a.workspace ? [a.workspace.id] : []));
}

/**
 * Whether a refused read of the invitations means "not for this person":
 * anybody but an owner (403 `NOT_AN_OWNER`), a session that ended (401, the
 * shell's to handle), and a deployment without the gear's route (404). The
 * block then shows nothing.
 */
export function notForThisPerson(error: unknown): boolean {
  const status = responseStatus(error);
  return status === 401 || status === 403 || status === 404;
}

/** The gear's reason and words for a refused answer. */
export function refusalOf(error: unknown): Refusal {
  const violation = parseProblemDetails(error).violations[0] as { type?: unknown; type_?: unknown } | undefined;
  const named = refusalReason(error) ?? violation?.type ?? violation?.type_;
  return {
    code: typeof named === 'string' && named ? named : null,
    text: refusalText(error) ?? errorMessage(error),
  };
}

/** The share's date, as the person's language writes a day; the ISO date when it cannot. */
export function dayText(at: string, language: string): string {
  const time = Date.parse(at);
  if (Number.isNaN(time)) return at;
  try {
    return new Intl.DateTimeFormat(language, { year: 'numeric', month: 'short', day: 'numeric' }).format(time);
  } catch {
    return at.slice(0, 10);
  }
}

/** An invitation's plan as the block read it: where its project would go, or that it could not be read. */
export type PlanRead = { kind: 'read'; plan: ShareWorkspacePlan } | { kind: 'failed' };

/**
 * What Accept does: accept at once `into` the vendor's workspace the plan
 * names; `ask` where the project goes, the company having no workspace of the
 * vendor's; accept at once and let the gear decide (`direct`) when the plan
 * could not be read; or wait while it is `reading`.
 */
export type AcceptStep =
  | { kind: 'into'; workspace: ShareWorkspace }
  | { kind: 'ask'; plan: ShareWorkspacePlan }
  | { kind: 'direct' }
  | { kind: 'reading' };

export function acceptStep(read: PlanRead | undefined): AcceptStep {
  if (!read) return { kind: 'reading' };
  if (read.kind === 'failed') return { kind: 'direct' };
  const workspace = read.plan.workspace;
  return workspace ? { kind: 'into', workspace } : { kind: 'ask', plan: read.plan };
}

/** Where the person puts an invitation's project when the company has no workspace of the vendor's. */
export type Place = { kind: 'new'; name: string } | { kind: 'existing'; id: string };

/** The longest workspace name the gear takes. */
export const WORKSPACE_NAME_MAX = 255;

/** Whether `place` can be sent: a name of 1 to 255 characters, or a workspace chosen. */
export function placeReady(place: Place): boolean {
  if (place.kind === 'existing') return place.id !== '';
  const name = place.name.trim();
  return name.length > 0 && [...name].length <= WORKSPACE_NAME_MAX;
}

/** The accept's body for `place`. */
export function acceptBody(place: Place): AcceptShareBody {
  return place.kind === 'existing' ? { workspace_id: place.id } : { workspace_name: place.name.trim() };
}

/**
 * What an accepted entry says of its workspace: made by the accept, or one the
 * company had; and which it is, for the entry's way to open it.
 */
export function workspaceNote(answer: Answer | undefined): { key: string; workspace: string; id: string } | null {
  if (answer?.kind !== 'accepted' || !answer.workspace) return null;
  return {
    key: answer.workspace.created ? 'invitation_workspace_made' : 'invitation_workspace_used',
    workspace: answer.workspace.name,
    id: answer.workspace.id,
  };
}
