/**
 * The projects this tab attached sources to (the frame's Connect source):
 * what a kit that syncs the sources reads, so that it syncs the ones added
 * rather than starting a project's whole first import again. Session storage
 * is the window's, so every realm in the tab reads the same record; the core
 * writes it and names no kit.
 */

const KEY = 'project/sources-attached-in-tab';

function read(): string[] {
  try {
    const raw = window.sessionStorage.getItem(KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : [];
    return Array.isArray(parsed) ? parsed.filter((id): id is string => typeof id === 'string') : [];
  } catch {
    return [];
  }
}

/** Notes that this tab attached sources to `projectId`. */
export function noteSourcesAttached(projectId: string): void {
  try {
    const ids = read();
    if (!ids.includes(projectId)) ids.push(projectId);
    window.sessionStorage.setItem(KEY, JSON.stringify(ids));
  } catch {
    // Storage denied: nothing remembers it, and a kit may import the project whole.
  }
}

/** Whether this tab attached sources to `projectId`. */
export function sourcesAttachedInTab(projectId: string): boolean {
  return read().includes(projectId);
}
