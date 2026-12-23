/**
 * The shell's address of a place, as a link's `href` (ADR-0028): the
 * `screen` entry with the level parameters in the shell's order
 * (`?screen=projects;org=…;workspace=…;project=…;section=…`), then the
 * parameters the screen there reads, as segments of their own (`&repo=…`).
 * Built here once, so a screen that links into another spells none of the
 * grammar, and a change to it is made in one place.
 */

/** A project, with the workspace and organization it is in: what its address names. */
export interface ProjectPlace {
  organizationId: string;
  workspaceId: string;
  projectId: string;
}

const projectEntry = (place: ProjectPlace): string =>
  `?screen=projects;org=${encodeURIComponent(place.organizationId)};workspace=${encodeURIComponent(place.workspaceId)};project=${encodeURIComponent(place.projectId)}`;

/**
 * Where one pull request of a project opens for review: the project's
 * `pull-requests` section, with the repository (`owner/name`) and the number
 * it reads.
 */
export function pullRequestAddress(place: ProjectPlace, pull: { repo: string; number: number }): string {
  return `${projectEntry(place)};section=pull-requests&repo=${encodeURIComponent(pull.repo)}&number=${pull.number}`;
}

/** The project the address `search` is at, or null where it names none (or not its workspace and organization). */
export function projectPlaceOf(search: string): ProjectPlace | null {
  const params = new URLSearchParams(search).get('screen')?.split(';') ?? [];
  const param = (name: string) => params.find((p) => p.startsWith(`${name}=`))?.slice(name.length + 1) || null;
  const organizationId = param('org');
  const workspaceId = param('workspace');
  const projectId = param('project');
  return organizationId && workspaceId && projectId ? { organizationId, workspaceId, projectId } : null;
}
