/**
 * A gear match as Project › Product › Gear match shows it: what the
 * gears-matcher service read in the project's specifications
 * (`GET /studio-product/v1/gear-matches/{match_id}`), and what a person can
 * do about each requirement (docs/design/product-gear-match.md §3). Pure.
 */

import type {
  GearMatchCandidate,
  GearMatchItem,
  GearMatchRequirement,
} from '@constructor-studio/project-product-shared/assembly/types';

// The wire shapes are mfe-shared's (`…/assembly/types`), as the client that
// reads them is: re-exported here, where the screens have always taken them.
export type {
  Coverage,
  GearMatch,
  GearMatchCandidate,
  GearMatchChange,
  GearMatchDecision,
  GearMatchDiff,
  GearMatchDocument,
  GearMatchItem,
  GearMatchQuestion,
  GearMatchRequirement,
  GearMatchState,
  GearMatchTotals,
  MatchAction,
  RequirementDecision,
} from '@constructor-studio/project-product-shared/assembly/types';

/** A match still on its way. */
export function isRunning(state: string): boolean {
  return state === 'queued' || state === 'running' || state === 'cancelling';
}

/** A coverage verdict as a chip's tone. */
export function coverageTone(coverage: string): 'ok' | 'warn' | 'danger' | 'info' | 'neutral' {
  switch (coverage) {
    case 'covered':
      return 'ok';
    case 'partial':
      return 'warn';
    case 'gap':
      return 'danger';
    case 'clarification_needed':
      return 'info';
    default:
      return 'neutral';
  }
}

/** The order requirements are shown in: what a person acts on first. */
const ACTION_ORDER: Record<string, number> = { propose: 0, answer: 1, create_gear: 2, review: 3, rerun: 4, none: 5 };

export function byAction(reqs: readonly GearMatchRequirement[]): GearMatchRequirement[] {
  return [...reqs].sort(
    (a, b) => (ACTION_ORDER[a.action] ?? 9) - (ACTION_ORDER[b.action] ?? 9) || a.requirement_id.localeCompare(b.requirement_id)
  );
}

/** Requirements whose coverage is `filter` (all for `all`). */
export function filtered(reqs: readonly GearMatchRequirement[], filter: string): GearMatchRequirement[] {
  return filter === 'all' ? [...reqs] : reqs.filter((r) => r.coverage === filter);
}

/**
 * What adding a candidate to the product would be: `in` (already picked),
 * `add` (the engine's catalogue has it), `unknown` (the catalogue the product
 * reads does not; it cannot be picked), `future` (no code yet).
 */
export function addability(
  c: GearMatchCandidate,
  picks: readonly string[],
  catalogue: ReadonlySet<string> | null
): 'in' | 'add' | 'unknown' | 'future' {
  if (picks.includes(c.pick)) return 'in';
  if (c.in_code === false) return 'future';
  if (catalogue && !catalogue.has(c.pick)) return 'unknown';
  return 'add';
}

/** The gear names spec-mapping's plan offers: where the two agree. */
export function specPlanGears(
  plan: readonly { candidates?: readonly { name?: string | null }[]; providers?: readonly { name: string }[] }[]
): Set<string> {
  const out = new Set<string>();
  for (const row of plan) {
    for (const c of row.candidates ?? []) if (c.name) out.add(c.name);
    for (const p of row.providers ?? []) out.add(p.name);
  }
  return out;
}

/** A requirement's id without the shared family prefix, for a compact list. */
export function shortId(id: string): string {
  const m = id.match(/-(fr|nfr)-(.+)$/);
  return m ? `${m[1]}-${m[2]}` : id;
}

/** The progress line's numbers, when the run says them. */
export function progressOf(item: GearMatchItem): { done: number; total: number } | null {
  const p = item.progress;
  if (!p || p.requirements_total == null || p.requirements_done == null || p.requirements_total <= 0) return null;
  return { done: p.requirements_done, total: p.requirements_total };
}

/** Words whose full stop does not end a sentence. */
const ABBREVIATIONS = new Set(['e.g.', 'i.e.', 'etc.', 'vs.', 'cf.', 'incl.', 'approx.', 'no.']);

/** The first sentence of a passage, at most 140 characters: a draft for a one-line description. */
function firstSentence(text: string): string {
  // A leading `Planned.` is the PRD's status marker, not the description; an abbreviation's full stop is not the end.
  const one = text.replace(/\s+/g, ' ').trim().replace(/^planned\.\s*/i, '');
  const stop = /[.!?](?=\s|$)/g;
  let end = -1;
  for (let m = stop.exec(one); m; m = stop.exec(one)) {
    const word = one.slice(0, m.index + 1).match(/(?:^|[\s(])([A-Za-z.]+)$/)?.[1]?.toLowerCase() ?? '';
    if (m[0] === '.' && ABBREVIATIONS.has(word)) continue;
    end = m.index;
    break;
  }
  const s = end > 0 ? one.slice(0, end + 1) : one;
  return s.length > 140 ? `${s.slice(0, 137).trimEnd()}…` : s;
}

/** A gap's draft for "Create a gear": a name from the requirement, the passage as what it is for. */
export function gapDraft(r: GearMatchRequirement): { name: string; problem: string; summary: string; useWhen: string } {
  const slug = shortId(r.requirement_id).replace(/^(fr|nfr)-/, '');
  const passage = (r.passage?.text ?? '')
    .split('\n')
    .filter((l) => l.trim() && !l.trim().startsWith('#') && !l.includes('**ID**'))
    .join(' ')
    .trim();
  const problem = passage || r.reason;
  return { name: slug, problem, summary: firstSentence(problem), useWhen: '' };
}

/**
 * What a person can do about a failed match, read off the server's sentence
 * (the matcher's problem code is kept in it): `null` when there is nothing
 * more to say than the sentence itself.
 */
export type FailureHint = 'not_a_template' | 'unreachable' | 'unauthorized';

export function failureHint(error: string | null | undefined): FailureHint | null {
  if (!error) return null;
  if (/\bnot_a_template\b/.test(error)) return 'not_a_template';
  if (/\b401\b|\bunauthorized\b/i.test(error)) return 'unauthorized';
  if (/did not answer/.test(error)) return 'unreachable';
  return null;
}

/**
 * What a requirement's card says it asks of the person. The matcher's
 * `propose` means "a gear could be added"; once every gear it proposes is in
 * the product, or none can be picked from the catalogue the product reads,
 * there is nothing to add, and the card says which.
 */
export function actionLabel(
  r: GearMatchRequirement,
  picks: readonly string[],
  catalogue: ReadonlySet<string> | null
): string {
  if (r.action !== 'propose') return r.action;
  const proposed = r.candidates.filter((c) => c.proposed);
  if (proposed.length === 0) return r.action;
  const can = proposed.map((c) => addability(c, picks, catalogue));
  if (can.includes('add')) return r.action;
  return can.every((a) => a === 'in') ? 'proposed_in_product' : 'proposed_not_pickable';
}
