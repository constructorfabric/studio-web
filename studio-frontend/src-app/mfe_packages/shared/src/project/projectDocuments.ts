/**
 * A project's own documents (the files uploaded to it), as a kit that keeps
 * them shares them with a list another kit draws, such as the project's
 * artifacts: their titles and dates, and how one opens. The kit that keeps
 * them publishes the share while its part of the screen is mounted, and
 * withdraws it when it goes; with that kit off there is none, and the list
 * shows only its own rows. Each realm loads its own copy of this module, so
 * the share lives on the window (`Symbol.for`), and a change is said with a
 * window event every realm hears.
 */

import { useEffect, useSyncExternalStore } from 'react';

export interface SharedDocument {
  id: string;
  title: string;
  /** ISO 8601. */
  updatedAt: string;
}

export interface ProjectDocumentsShare {
  documents: readonly SharedDocument[];
  /** Not read yet: a list that counts them waits. */
  loading: boolean;
  /** Opens one in the place that shows it. */
  open: (document: SharedDocument) => void;
}

const STORE = Symbol.for('constructor-studio.project.documents-share');
export const PROJECT_DOCUMENTS_CHANGED_EVENT = 'studio:project-documents-changed';

function store(): Map<string, ProjectDocumentsShare> {
  const holder = globalThis as unknown as Record<symbol, Map<string, ProjectDocumentsShare> | undefined>;
  return (holder[STORE] ??= new Map());
}

function changed(projectId: string): void {
  window.dispatchEvent(new CustomEvent(PROJECT_DOCUMENTS_CHANGED_EVENT, { detail: { projectId } }));
}

/** Shares `share` for `projectId`, in place of the one there was. */
export function shareProjectDocuments(projectId: string, share: ProjectDocumentsShare): void {
  store().set(projectId, share);
  changed(projectId);
}

/** Withdraws `share` for `projectId`, if it is still the one shared. */
export function withdrawProjectDocuments(projectId: string, share: ProjectDocumentsShare): void {
  if (store().get(projectId) !== share) return;
  store().delete(projectId);
  changed(projectId);
}

/** The share for `projectId`; null when no kit shares the project's documents. */
export function projectDocumentsOf(projectId: string): ProjectDocumentsShare | null {
  return store().get(projectId) ?? null;
}

function subscribe(onChange: () => void): () => void {
  window.addEventListener(PROJECT_DOCUMENTS_CHANGED_EVENT, onChange);
  return () => window.removeEventListener(PROJECT_DOCUMENTS_CHANGED_EVENT, onChange);
}

/** The share for `projectId`, read again whenever any realm shares or withdraws one. */
export function useSharedProjectDocuments(projectId: string): ProjectDocumentsShare | null {
  const read = () => projectDocumentsOf(projectId);
  return useSyncExternalStore(subscribe, read, read);
}

/** Shares `share` for `projectId` while the calling component is mounted and it is not null. */
export function useShareProjectDocuments(projectId: string | null, share: ProjectDocumentsShare | null): void {
  useEffect(() => {
    if (!projectId || !share) return;
    shareProjectDocuments(projectId, share);
    return () => withdrawProjectDocuments(projectId, share);
  }, [projectId, share]);
}
