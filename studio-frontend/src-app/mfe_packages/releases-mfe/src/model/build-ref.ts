/**
 * The ref "Build in <environment>" takes: the repository's branches as the
 * server's checkout last fetched them (`GET /project-build/refs`, with
 * `fetch=true` up to the provider first), newest first, the one proposed --
 * the branch last pushed from the IDE, else the base -- and another ref typed
 * in (a tag, a commit).
 */

import type { BuildRefs } from '../api/types';

export interface RefOption {
  name: string;
  /** Its tip, seven characters. */
  shortSha: string;
  committedAt: string | null;
  subject: string | null;
  /** The branch a build takes when none is named. */
  base: boolean;
}

/** The branches to pick from, newest first as the server read them; the base among them even before any sync. */
export function refOptions(refs: BuildRefs | null): RefOption[] {
  if (!refs) return [];
  const options: RefOption[] = refs.items.map((b) => ({
    name: b.name,
    shortSha: b.commit.slice(0, 7),
    committedAt: b.committed_at ?? null,
    subject: b.subject ?? null,
    base: b.name === refs.base_branch,
  }));
  if (refs.base_branch && !options.some((o) => o.base)) {
    options.push({ name: refs.base_branch, shortSha: '', committedAt: null, subject: null, base: true });
  }
  return options;
}

/** The ref the picker opens on: the server's proposal, else the base; empty when nothing was read. */
export function initialRef(refs: BuildRefs | null): string {
  return refs?.suggested?.trim() || refs?.base_branch || '';
}

/**
 * Whether `text` can name a ref as the build request takes one: letters,
 * digits, `.`, `-`, `_` and `/`, at most 200, not starting with `-`. Empty is
 * fine: it means the base.
 */
export function refError(text: string): 'invalid' | null {
  const r = text.trim();
  if (!r) return null;
  return r.length > 200 || r.startsWith('-') || !/^[A-Za-z0-9._/-]+$/.test(r) ? 'invalid' : null;
}

/**
 * What the build request names as `ref`: nothing for the base branch (the
 * server then builds what it would without the picker -- a saved product
 * branch, a protected environment's pin), else the ref typed or picked.
 */
export function refToSend(chosen: string, refs: BuildRefs | null): string | undefined {
  const r = chosen.trim();
  if (!r || refError(r)) return undefined;
  if (refs && r === refs.base_branch) return undefined;
  return r;
}

/** The longest subject a branch's line shows: the list stays a list, not a log. */
const SUBJECT_MAX = 60;

/** One branch's line in the picker: `name (base) · 1234567 · subject`. */
export function refOptionLabel(o: RefOption, baseWord: string): string {
  const subject = o.subject && o.subject.length > SUBJECT_MAX ? `${o.subject.slice(0, SUBJECT_MAX - 1)}…` : o.subject;
  return [o.base ? `${o.name} (${baseWord})` : o.name, o.shortSha, subject].filter(Boolean).join(' · ');
}

/** Whether `value` is no branch on the list -- a tag or a commit typed in -- so the picker shows it as another ref. */
export function isOtherRef(value: string, options: RefOption[]): boolean {
  const r = value.trim();
  return r !== '' && !options.some((o) => o.name === r);
}

/** Every repository whose branches could not be fetched when asked, with why: the project's, then its others'. */
export function fetchWarnings(refs: BuildRefs | null): string[] {
  if (!refs) return [];
  return [refs.fetch_warning, ...(refs.sources?.items ?? []).map((s) => s.fetch_warning)].filter(
    (w): w is string => !!w
  );
}
