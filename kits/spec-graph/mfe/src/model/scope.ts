/**
 * Which documents a project's graph reads, as the setup form asks for them, and
 * the scope string they become.
 *
 * They are folders of the repository. One named `…/docs` is a part of the
 * repository with documents of its own, beside its code (`gears/a/docs` is
 * `gears/a` in the scope): its graph is named by its path. The others are read
 * together, under one name (`--docs-root docs --docs-root architecture --name shop`).
 *
 * And how the project traces requirements to design (`--trace`): `auto` lets the
 * engine read it from the repository; `strict` (by CPT id), `mixed` (ids, labels, prose: the
 * trace rules are advice) or `none` (no CPT: the graph and the rules leave the CPT layer out).
 */

export type TraceMode = 'auto' | 'strict' | 'mixed' | 'none';
export const TRACE_MODES: TraceMode[] = ['auto', 'strict', 'mixed', 'none'];

export interface Documents {
  /** The folders, relative to the repository's root. */
  folders: string[];
  /** The label of the folders read together. */
  name: string;
  /** How requirements are traced to design; auto when absent. */
  trace?: TraceMode;
}

/** A folder as it is typed: one word, without the slashes around it. */
export const folderOf = (s: string) =>
  s
    .trim()
    .replace(/^\.?\/+|\/+$/g, '')
    .replace(/^\.$/, '');

/** A label the gear accepts: letters, digits, `.`, `_`, `-`. */
export const labelOf = (s: string) =>
  s
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9._-]+/g, '-')
    .replace(/^-+|-+$/g, '');

const OWN = '/docs';
/** Whether a folder's documents are a graph's under its own name. */
const ownName = (folder: string) => folder.endsWith(OWN);

/** Whether the name is asked for: some folders go under it. */
export const needsName = (d: Documents) => !d.folders.every(ownName);

/** What is missing, as a translation key; null when the documents can be read. */
export function invalid(d: Documents): string | null {
  if (!d.folders.length) return 'setup_need_folder';
  if (needsName(d) && !labelOf(d.name)) return 'setup_need_name';
  return null;
}

/** The scope string the gear reads. */
export function scopeOf(d: Documents): string {
  const together = d.folders.filter((f) => !ownName(f));
  return [
    ...(d.trace && d.trace !== 'auto' ? [`--trace ${d.trace}`] : []),
    ...together.map((f) => `--docs-root ${f}`),
    ...(together.length ? [`--name ${labelOf(d.name)}`] : []),
    ...d.folders.filter(ownName).map((f) => f.slice(0, -OWN.length)),
  ].join(' ');
}

/** A scope string read back into the form (proposed, or of a project set up before). */
export function documentsOf(scope: string | undefined): Documents {
  const read: Documents = { folders: [], name: '', trace: 'auto' };
  const words = (scope ?? '').split(/\s+/).filter(Boolean);
  for (let i = 0; i < words.length; i += 1) {
    const word = words[i];
    if (word === '--docs-root') read.folders.push(folderOf(words[(i += 1)] ?? ''));
    else if (word === '--name') read.name = words[(i += 1)] ?? '';
    else if (word === '--trace') {
      const asked = words[(i += 1)] as TraceMode;
      if (TRACE_MODES.includes(asked)) read.trace = asked;
    } else if (word !== '.') read.folders.push(folderOf(word) + OWN);
  }
  read.folders = [...new Set(read.folders)].filter(Boolean);
  return read;
}
