/** Types of frontend-scope.mjs, for the TypeScript that imports it. */
export interface FrontendPackage {
  /** As kits-layout names it: its folder under src-app/mfe_packages, or its package name without the scope. */
  name: string;
  /** Its package.json name: the name of its Vitest project. */
  packageName: string;
  /** Its folder, absolute. */
  dir: string;
  /** The kit's slug for a package in its kit's folder, else null. */
  kit: string | null;
  /** Its vitest.config.ts, absolute, or null when it has none. */
  vitestConfig: string | null;
  /** Whether it has a `type-check` script. */
  typeCheck: boolean;
  /** The package names it depends on, of every kind. */
  deps: string[];
}
export interface Scope {
  /** Everything runs; `projects` and `typeCheck` then list all. */
  full: boolean;
  reason: string;
  /** The package names the files touch directly. */
  changed: string[];
  /** The Vitest projects to run, `root` and `shell` first. */
  projects: string[];
  /** The package names whose `type-check` to run. */
  typeCheck: string[];
}
export const ALWAYS_PROJECTS: readonly string[];
/** The shell's suites that read the full build's output, relative to src-app/. */
export const BUILD_OUTPUT_TESTS: readonly string[];
/** Their project, left out of `shell`. */
export const BUILD_OUTPUT_PROJECT: string;
export function listFrontendPackages(frontendRoot: string): FrontendPackage[];
export function listVitestProjects(frontendRoot: string): { name: string; config: string }[];
export function selectScope(files: string[], packages: FrontendPackage[], repoRoot: string): Scope;
/** The step outputs of a scope for CI's test-frontend. */
export function scopeOutputs(scope: Scope): { full: string; vitest_args: string; type_check_only: string; type_check_skip: string };
