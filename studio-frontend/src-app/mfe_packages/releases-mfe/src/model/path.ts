/* A project's path to running (#1050): Product → Build → Image →
 * Environment → Running, as the server decides it from what the project
 * keeps (`GET /studio-environments/v1/project-path`); the release map shows a
 * step that failed or blocks under its stage. What a step's
 * action does on this screen, which deploy the address names (the Inbox's
 * "A Research deploy you asked for failed" opens one, #1054), and the
 * Research target of the one deploy dialog (#1053) are decided here too. */

import type { CodeTip, DeployEnvironment, DeployEnvironmentInput, PathAction } from "../api/types";

/** What pressing a step's (or a cause's) button does on Releases. */
export type Intent =
  | { kind: "screen"; route: string }
  | { kind: "tab"; tab: "build" | "deploy" }
  | { kind: "deploy"; environmentId: string | null; research: boolean }
  | { kind: "deployment"; id: string }
  | { kind: "url"; url: string }
  | { kind: "rebuild" }
  /** A new release: a build of the tip of the project's branch. */
  | { kind: "release" }
  | { kind: "none" };

/** The screens a step leads to, by their routes. */
export const ROUTES = {
  sources: "/projects/sources",
  product: "/product",
  connections: "/connections",
  infrastructure: "/infrastructure",
} as const;

export function intentOf(a: Pick<PathAction, "kind"> & Partial<PathAction>, deploymentId?: string | null): Intent {
  switch (a.kind) {
    case "open_sources":
      return { kind: "screen", route: ROUTES.sources };
    case "open_product":
    case "open_gear":
      return { kind: "screen", route: ROUTES.product };
    case "build":
      if (a.commit) return { kind: "release" };
      return { kind: "tab", tab: "build" };
    case "open_build":
    case "set_own_build":
      return { kind: "tab", tab: "build" };
    case "rebuild":
      return { kind: "rebuild" };
    case "deploy":
    case "retry":
      return { kind: "deploy", environmentId: a.environment_id ?? null, research: false };
    case "choose_hardware":
      return { kind: "deploy", environmentId: null, research: true };
    case "bind_profile":
    case "provide_secret":
    case "check_environment":
      return { kind: "tab", tab: "deploy" };
    case "sign_in":
      return { kind: "screen", route: ROUTES.connections };
    case "ask_admin":
    case "ask_organization":
      return { kind: "screen", route: ROUTES.infrastructure };
    case "open_deployment":
    case "open_log": {
      const id = a.deployment_id ?? deploymentId ?? null;
      return id ? { kind: "deployment", id } : { kind: "tab", tab: "deploy" };
    }
    case "open_app":
      return a.url ? { kind: "url", url: a.url } : { kind: "none" };
    default:
      return { kind: "none" };
  }
}

/** Two commit ids name the same commit: one may be a prefix of the other. */
export function sameCommit(a: string | null | undefined, b: string | null | undefined): boolean {
  const x = (a ?? "").trim();
  const y = (b ?? "").trim();
  return x.length >= 7 && y.length >= 7 && (x.startsWith(y) || y.startsWith(x));
}

/**
 * How far `commit` is behind the tip of the project's branch: null when it is
 * the tip, when nothing newer is known, or when the tip is not known (no sync
 * yet); else the commits since, `commits` null when the server could not count.
 */
export function codeMovedOn(tip: CodeTip | null | undefined, commit: string | null | undefined): { commits: number | null } | null {
  if (!tip?.commit || !commit?.trim() || sameCommit(tip.commit, commit)) return null;
  const known = (tip.behind ?? []).find((b) => sameCommit(b.commit, commit));
  if (!known) return { commits: null };
  if (known.commits === 0) return null;
  return { commits: known.commits ?? null };
}

/** A commit as a button names it. */
export const shortSha = (commit: string) => commit.slice(0, 7);

/** The deploy the address names (`…&deployment=<id>`), as the Inbox links it. */
export function deploymentFromSearch(search: string): string | null {
  try {
    const id = new URLSearchParams(search).get("deployment");
    return id && /^[0-9a-f-]{8,}$/i.test(id) ? id : null;
  } catch {
    return null;
  }
}

/** The Research environment that runs in `researchProject`, if the project
 *  has one: the dialog reuses it rather than adding another, whatever its
 *  name, hardware or sign-in -- one environment per Research project (#1053).
 *  The project's own comes before one of the organization's. */
export function researchEnvironmentFor(
  environments: readonly DeployEnvironment[],
  researchProject: string,
): DeployEnvironment | undefined {
  const mine = environments.filter((e) => e.kind === "research" && e.research_project === researchProject);
  return mine.find((e) => !!e.project_id) ?? mine[0];
}

/** Whether `env` must be changed to run on `hardware` with `connection`: the
 *  dialog asks the server to add the environment again, which changes the
 *  one it has for that Research project instead (#1053). An organization's
 *  environment is not the project's to change. */
export function researchEnvironmentStale(env: DeployEnvironment, connection: string, hardware: string | null): boolean {
  return !!env.project_id && (env.connection_id !== connection || (env.research_hardware ?? null) !== (hardware || null));
}

const slug = (s: string) =>
  s
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");

/** An environment's name for a Research project: the server takes only a DNS
 *  label (lowercase letters, digits and '-', at most 63), so "Example project"
 *  becomes `research-example-project`. The hardware is not in it: it is a
 *  setting of the one environment. Two Research projects of one name get the
 *  second's id start: `research-example-project-8fae83`. */
export function researchEnvironmentName(researchProject: { id: string; name: string }, taken: readonly string[] = []): string {
  const base = `research-${slug(researchProject.name) || slug(researchProject.id) || "project"}`.slice(0, 63).replace(/-+$/, "");
  if (!taken.includes(base)) return base;
  const tail = `-${slug(researchProject.id).slice(0, 6) || "2"}`;
  return `${base.slice(0, 63 - tail.length).replace(/-+$/, "")}${tail}`;
}

/** A project's own Research environment, on the caller's own sign-in. */
export function researchEnvironmentInput(
  connectionId: string,
  researchProject: { id: string; name: string },
  hardware: string | null,
  taken: readonly string[] = [],
): DeployEnvironmentInput {
  return {
    name: researchEnvironmentName(researchProject, taken),
    description: "",
    kind: "research",
    connection_id: connectionId,
    research_project: researchProject.id,
    research_hardware: hardware || null,
    registry: "",
    database: "none",
    protected: false,
  };
}

/** The caller's Research projects as the picker lists them: those whose
 *  Deployment is on (or not known) first, the others after, in Research's
 *  order within each. */
export function pickableResearchProjects<P extends { deployment_enabled?: boolean | null }>(projects: readonly P[]): P[] {
  return [...projects.filter((p) => p.deployment_enabled !== false), ...projects.filter((p) => p.deployment_enabled === false)];
}

/** A build or a deploy that has ended. */
export function ended(state: string): boolean {
  return ["passed", "failed", "cancelled", "succeeded", "declined"].includes(state);
}
