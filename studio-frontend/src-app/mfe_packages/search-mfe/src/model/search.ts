/**
 * Search across the organization in scope, apart from React.
 *
 * What the old prototype let a person find, gathered in one box: its path-bar
 * picker searched the workspaces and their projects by name (`App.tsx`,
 * "Search…"); the kits whose search the core's port asks (`GET
 * /studio-user/v1/me/search`) find what the projects' sources hold. A place
 * is matched here, in the browser — the lists are the organization's own and
 * small; the kits search on the server.
 */

/** A workspace or a project of the organization in scope. */
export interface Place {
  kind: 'workspace' | 'project';
  id: string;
  name: string;
  /** The project's workspace; the workspace's own id for a workspace. */
  workspaceId: string;
  workspaceName: string;
}

/**
 * Places whose name matches every word of `query`, best first: a name that
 * starts with the query, then one with a word that does, then any containing
 * it; workspaces before projects on a tie, then by name. An empty query lists
 * nothing — the places are a click away in the path bar.
 */
export function matchPlaces(query: string, places: readonly Place[], limit = 12): Place[] {
  const q = query.trim().toLowerCase();
  if (!q) return [];
  const words = q.split(/\s+/);
  const rank = (place: Place): number => {
    const name = place.name.toLowerCase();
    if (!words.every((word) => name.includes(word) || place.workspaceName.toLowerCase().includes(word))) return -1;
    if (name.startsWith(q)) return 0;
    if (name.split(/[\s\-_./]+/).some((part) => part.startsWith(words[0]))) return 1;
    if (name.includes(q)) return 2;
    return 3;
  };
  return places
    .map((place) => ({ place, rank: rank(place) }))
    .filter((entry) => entry.rank >= 0)
    .sort(
      (a, b) =>
        a.rank - b.rank ||
        (a.place.kind === b.place.kind ? 0 : a.place.kind === 'workspace' ? -1 : 1) ||
        a.place.name.localeCompare(b.place.name)
    )
    .slice(0, limit)
    .map((entry) => entry.place);
}

/**
 * One thing a kit's search found, as the core's search port answers it
 * (`GET /studio-user/v1/me/search`, `FoundHitDto`). Its `kind` is the port's
 * word (`repository`, `file`, `issue`, `pull_request`, `commit`,
 * `comment`, `person`); any other reads as something found.
 */
export interface FoundHitDto {
  provider: string;
  id: string;
  kind: string;
  title: string;
  detail: string;
  url?: string | null;
  project_id?: string | null;
  workspace_id?: string | null;
  path?: string | null;
}

/** What the kits' searches found, and which providers apply to the organization. */
export interface SearchFound {
  items: FoundHitDto[];
  total: number;
  /** None: no kit here searches, and Search shows its places only. */
  providers: string[];
  /** The providers that could not be read, each with why. */
  unread: string[];
}

/** One thing a kit found, and how it opens. */
export interface ArtifactHit {
  id: string;
  /** The port's word for what it is. */
  kind: string;
  title: string;
  /** A file's path, an issue's number… what tells two hits apart. */
  detail: string;
  url: string | null;
  projectId: string | null;
  workspaceId: string | null;
  path: string | null;
  /**
   * `editor`: a file of a project in the workspace on screen, opened in the
   * project's IDE (the shell's artifact request keeps the workspace in scope);
   * `project`: a file of a project elsewhere, whose project is opened instead;
   * `link`: where it came from (the provider's page); `none`: nothing to open.
   */
  opens: 'editor' | 'project' | 'link' | 'none';
}

/**
 * A title as a person reads it: HTML comments out (a bot's pull request or comment body opens with
 * `<!-- coderabbit-ai-generated:v1 -->`, and the indexer keeps that as the title; walk 2026-11-16), whitespace folded.
 * A comment left open is cut where it starts.
 */
export function plainTitle(text: string): string {
  return text
    .replace(/<!--[\s\S]*?-->/g, ' ')
    .replace(/<!--[\s\S]*$/, ' ')
    .replace(/\s+/g, ' ')
    .trim();
}

export function artifactHit(found: FoundHitDto, scope: { workspaceId: string | null }): ArtifactHit {
  const path = found.path || null;
  const projectId = found.project_id || null;
  const workspaceId = found.workspace_id || null;
  const url = found.url || null;
  let opens: ArtifactHit['opens'] = url ? 'link' : 'none';
  if (path && projectId) {
    opens = workspaceId && workspaceId === scope.workspaceId ? 'editor' : workspaceId ? 'project' : opens;
  }
  const title = plainTitle(found.title);
  return { id: found.id, kind: found.kind, title: title || found.id, detail: found.detail, url, projectId, workspaceId, path, opens };
}

/** The shortest query sent to the kits: one letter matches everything (the port's `MIN_TEXT_CHARS`). */
export const MIN_ARTIFACT_QUERY = 2;
