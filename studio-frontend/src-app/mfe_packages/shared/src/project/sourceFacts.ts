/**
 * What a kit says about each of a project's sources, for the list another kit
 * draws of them: a column of facts by source path, and rows of its own. The list that shows the
 * sources (the project-git kit's Sources table) draws every column published
 * for the project beside its own, and names no kit; a kit that counts
 * something per source (the Specs kit's specs) publishes its column while its
 * part of the screen is mounted, and withdraws it when it goes. With the kit
 * off, its column is not there.
 *
 * Each realm loads its own copy of this module, so the columns live on the
 * window (`Symbol.for`), and a change is said with a window event every realm
 * hears.
 */

import { useEffect, useSyncExternalStore } from 'react';

/** One source's fact: what the cell says, and the number behind it, for sums and links. */
export interface SourceFact {
  text: string;
  /** Said after the text, quieter ("· 154 doc files"). */
  detail?: string | null;
  /** The number behind the text; absent when the fact is unknown. A link is offered above zero. */
  value?: number | null;
}

/**
 * A row the publisher adds to the list that is no repository of the
 * project, such as the files uploaded to it. The list draws its name, its
 * fact in the publisher's column and when it last changed; every other
 * column says nothing of it.
 */
export interface SourceFactRow {
  id: string;
  name: string;
  note?: string | null;
  /** When it last changed (ISO 8601). */
  lastAt?: string | null;
  fact: SourceFact;
  /** What opening it says and does; absent where nothing shows it. */
  open?: { label: string; run: () => void } | null;
}

export interface SourceFactColumn {
  /** Unique among the project's columns: the publisher's own. */
  id: string;
  /** The column's header, in the person's language. */
  label: string;
  /** Ascending; then by id. */
  order?: number;
  /** A CSS width for the column; the list's default without one. */
  width?: string;
  /** By the source's `full_path` (`ProjectSource.full_path`). A source not listed has no fact. */
  cells: Readonly<Record<string, SourceFact>>;
  /** What the column adds up to, for the list's footer ("23 specs from sources"); none when absent. */
  summary?: string | null;
  /**
   * Opening what came out of one source: the list offers it on the row's
   * menu and on a count above zero. Absent where nothing shows it.
   */
  open?: { label: string; source: (fullPath: string) => void } | null;
  /** Rows of the publisher's own, after the repositories. */
  rows?: readonly SourceFactRow[];
}

const STORE = Symbol.for('constructor-studio.project.source-facts');
export const SOURCE_FACTS_CHANGED_EVENT = 'studio:source-facts-changed';

type Store = Map<string, Map<string, SourceFactColumn>>;

function store(): Store {
  const holder = globalThis as unknown as Record<symbol, Store | undefined>;
  return (holder[STORE] ??= new Map());
}

/** The last answer for each project, kept while what it holds is the same: `useSyncExternalStore` needs that. */
const snapshots = new Map<string, readonly SourceFactColumn[]>();
const NONE: readonly SourceFactColumn[] = [];

function changed(projectId: string): void {
  window.dispatchEvent(new CustomEvent(SOURCE_FACTS_CHANGED_EVENT, { detail: { projectId } }));
}

/** Publishes `column` for `projectId`, in place of the one with its id. */
export function publishSourceFacts(projectId: string, column: SourceFactColumn): void {
  const project = store().get(projectId) ?? new Map<string, SourceFactColumn>();
  project.set(column.id, column);
  store().set(projectId, project);
  changed(projectId);
}

/** Withdraws the column `id` of `projectId`. */
export function withdrawSourceFacts(projectId: string, id: string): void {
  const project = store().get(projectId);
  if (!project?.delete(id)) return;
  if (project.size === 0) store().delete(projectId);
  changed(projectId);
}

/** The columns published for `projectId`, in their order. */
export function sourceFactsOf(projectId: string): readonly SourceFactColumn[] {
  const project = store().get(projectId);
  if (!project) return NONE;
  return [...project.values()].sort(
    (a, b) => (a.order ?? Number.MAX_SAFE_INTEGER) - (b.order ?? Number.MAX_SAFE_INTEGER) || a.id.localeCompare(b.id)
  );
}

function subscribe(onChange: () => void): () => void {
  window.addEventListener(SOURCE_FACTS_CHANGED_EVENT, onChange);
  return () => window.removeEventListener(SOURCE_FACTS_CHANGED_EVENT, onChange);
}

/** The columns published for `projectId`, read again whenever any realm publishes or withdraws one. */
export function useSourceFacts(projectId: string): readonly SourceFactColumn[] {
  const read = () => {
    const columns = sourceFactsOf(projectId);
    const last = snapshots.get(projectId);
    if (last && sameColumns(last, columns)) return last;
    snapshots.set(projectId, columns);
    return columns;
  };
  return useSyncExternalStore(subscribe, read, read);
}

function sameColumns(a: readonly SourceFactColumn[], b: readonly SourceFactColumn[]): boolean {
  return a.length === b.length && a.every((column, i) => column === b[i]);
}

/**
 * Publishes `column` for `projectId` while the calling component is mounted
 * and the column is not null, and withdraws it after. Publish a new object
 * only when what it says changed: every new one redraws the list.
 */
export function usePublishSourceFacts(projectId: string | null, column: SourceFactColumn | null): void {
  useEffect(() => {
    if (!projectId || !column) return;
    publishSourceFacts(projectId, column);
    return () => withdrawSourceFacts(projectId, column.id);
  }, [projectId, column]);
}
