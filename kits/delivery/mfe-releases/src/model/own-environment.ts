/* An environment of a project with its own build (ADR-0054 §7): the
 * repository's Dockerfiles and its chart, or Studio's default one. Such a
 * project has one implicit profile, so the person never picks one: the
 * environment is bound by itself -- with the profile the server builds with
 * when nothing is bound (`profile_for`: `prod`) -- as an address is saved or a
 * build deployed there. What the release gets there is the binding's values:
 * the default chart's `host` (its required address), or a repository chart's
 * own keys. */

import type { EnvironmentBinding, PathStep } from "../api/types";

/** The profile the server takes for an environment nothing is bound to. */
export const OWN_PROFILE = "prod";

/** The environment's binding, if it has one. */
export function bindingOf(bindings: readonly EnvironmentBinding[], environment: string): EnvironmentBinding | null {
  return bindings.find((b) => b.environment_id === environment) ?? null;
}

/** The profile an environment runs: the one bound, else the build's, else the server's default. */
export function ownProfile(
  bindings: readonly EnvironmentBinding[],
  environment: string,
  buildProfile?: string | null,
): string {
  return bindingOf(bindings, environment)?.profile || buildProfile?.trim() || OWN_PROFILE;
}

/** The default chart's address in an environment: the binding's `host`. */
export function hostOf(bindings: readonly EnvironmentBinding[], environment: string): string {
  const host = bindingOf(bindings, environment)?.values?.host;
  return typeof host === "string" ? host : "";
}

/** `shop.example.org`: a host name, no scheme, path or port. Empty is not one. */
export function isHost(host: string): boolean {
  const h = host.trim();
  return h.length > 0 && h.length <= 253 && /^(?=.{1,253}$)([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?)(\.[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?)*$/i.test(h);
}

/** What a person types as an address, as the chart takes it: no scheme, no path. */
export function cleanHost(input: string): string {
  return input
    .trim()
    .replace(/^[a-z][a-z0-9+.-]*:\/\//i, "")
    .replace(/[/?#].*$/, "")
    .toLowerCase();
}

/** The bindings with the environment's values replaced, its binding made
 *  when it had none. Every other environment's binding stays as it is. */
export function withValues(
  bindings: readonly EnvironmentBinding[],
  environment: string,
  values: Record<string, unknown>,
  buildProfile?: string | null,
): EnvironmentBinding[] {
  const profile = ownProfile(bindings, environment, buildProfile);
  const was = bindingOf(bindings, environment);
  const next: EnvironmentBinding = { ...(was ?? {}), profile, environment_id: environment, values };
  return was ? bindings.map((b) => (b === was ? next : b)) : [...bindings, next];
}

/** The bindings with the environment's address set (or cleared when empty),
 *  its other values kept. */
export function withHost(
  bindings: readonly EnvironmentBinding[],
  environment: string,
  host: string,
  buildProfile?: string | null,
): EnvironmentBinding[] {
  const { host: _old, ...rest } = bindingOf(bindings, environment)?.values ?? {};
  const h = cleanHost(host);
  return withValues(bindings, environment, h ? { ...rest, host: h } : rest, buildProfile);
}

/** The bindings a deploy to `environment` needs saved first: null when it is
 *  bound already, else the list with it bound to the build's profile. */
export function bindingsForDeploy(
  bindings: readonly EnvironmentBinding[],
  environment: string,
  buildProfile?: string | null,
): EnvironmentBinding[] | null {
  if (bindingOf(bindings, environment)) return null;
  return [...bindings, { profile: ownProfile(bindings, environment, buildProfile), environment_id: environment }];
}

/** One line of a repository chart's values as the editor shows it. */
export interface ValueRow {
  key: string;
  value: string;
}

/** A binding's values as rows: a string as it is, anything else as JSON. */
export function rowsOf(values: Record<string, unknown> | null | undefined): ValueRow[] {
  return Object.entries(values ?? {}).map(([key, v]) => ({ key, value: typeof v === "string" ? v : JSON.stringify(v) }));
}

/** Rows back to values: a value that reads as JSON (a number, `true`, an
 *  object) is that, anything else a string; rows with no key are dropped.
 *  A key given twice is the problem named. */
export function valuesOf(rows: readonly ValueRow[]): { values: Record<string, unknown>; duplicate: string | null } {
  const values: Record<string, unknown> = {};
  for (const r of rows) {
    const key = r.key.trim();
    if (!key) continue;
    if (key in values) return { values, duplicate: key };
    values[key] = parsed(r.value);
  }
  return { values, duplicate: null };
}

function parsed(text: string): unknown {
  const s = text.trim();
  if (/^(-?\d+(\.\d+)?|true|false|null|\{[\s\S]*\}|\[[\s\S]*\])$/.test(s)) {
    try {
      return JSON.parse(s);
    } catch {
      return text;
    }
  }
  return text;
}

/** The environment-step checks that mean nothing for an own build: the
 *  profile bound (there is one, bound by itself). */
export const OWN_BUILD_HIDDEN_CHECKS = new Set(["PROFILE_BOUND"]);

/** A path step as an own build's project reads it: without the profile
 *  checks and their action; nothing at all when they were all it lacked (a
 *  server before it knew so). Any other project's step as it is. */
export function ownStep(step: PathStep | undefined, own: boolean): PathStep | undefined {
  if (!step || !own) return step;
  const hidden = step.checklist.filter((c) => OWN_BUILD_HIDDEN_CHECKS.has(c.code));
  if (hidden.length === 0 && step.action?.kind !== "bind_profile") return step;
  const checklist = step.checklist.filter((c) => !OWN_BUILD_HIDDEN_CHECKS.has(c.code));
  const action = step.action?.kind === "bind_profile" ? null : step.action;
  const lacking = checklist.some((c) => !c.done);
  if (!lacking && !step.cause && step.state === "blocked") return undefined;
  return { ...step, checklist, action };
}
