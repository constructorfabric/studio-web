// The frontend's test projects, and which of them a change needs.
//
// One Vitest run (vitest.config.ts, `test.projects`) covers every project:
//
// * `root`  -- vitest.root.config.ts: the build scripts and dist-lib (node);
// * `shell` -- src-app/vitest.config.ts: the shell app, but for
//   `shell-build-output` -- its suites that read the full build's output;
// * every workspace package (scripts/lib/kits-layout.mjs: the core's MFEs,
//   a kit's MFEs and its library packages) with a vitest.config.ts of its
//   own, as its project, named by its package.json name.
//
// A branch run tests only what a change can break (`selectScope`): the
// packages it touches and every package that depends on them (package.json
// dependencies), plus `root` and `shell` always -- they read every kit's
// files from disk (kits-layout, localeParity, workspace-pins, ...), which no
// module graph shows. A change to what every package builds on (mfe-shared,
// shell-sdk, the lock file, the shared Vitest/ESLint/TypeScript configs, the
// root package's own src/scripts/__tests__, the workflow) runs everything.

import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { KIT_LIBRARY_DIR, KIT_MFE_DIR, listKitLibraries, listMfePackages } from './kits-layout.mjs';

/** The two projects every run has. */
export const ALWAYS_PROJECTS = Object.freeze(['root', 'shell']);

/**
 * The shell's suites that read the full build's output
 * (public/generated-mfe-manifests.json, the MFEs' dist/), relative to
 * src-app/. They are a project of their own, `shell-build-output`, left out
 * of `shell`, so CI runs every other suite before the build and these after.
 */
export const BUILD_OUTPUT_TESTS = Object.freeze([
  'app/mfe/generatedBootstrap.test.ts',
  'app/mfe/overlayContract.test.ts',
]);

/** The project of BUILD_OUTPUT_TESTS. */
export const BUILD_OUTPUT_PROJECT = 'shell-build-output';

/**
 * @typedef {{
 *   name: string,
 *   packageName: string,
 *   dir: string,
 *   kit: string | null,
 *   vitestConfig: string | null,
 *   typeCheck: boolean,
 *   deps: string[],
 * }} FrontendPackage
 *   `name` as kits-layout names it (folder, or package name without scope);
 *   `packageName` its package.json name; `dir` absolute; `vitestConfig` its
 *   vitest.config.ts, absolute, or null; `typeCheck` whether it has a
 *   `type-check` script; `deps` the package names it depends on (all kinds).
 */

/**
 * Every workspace package of studio-frontend, sorted by name.
 * @param {string} frontendRoot
 * @returns {FrontendPackage[]}
 */
export function listFrontendPackages(frontendRoot) {
  const entries = [...listMfePackages(frontendRoot), ...listKitLibraries(frontendRoot)];
  return entries
    .map((entry) => {
      const pkg = JSON.parse(readFileSync(path.join(entry.dir, 'package.json'), 'utf8'));
      const vitestConfig = path.join(entry.dir, 'vitest.config.ts');
      const deps = new Set();
      for (const field of ['dependencies', 'devDependencies', 'peerDependencies', 'optionalDependencies']) {
        for (const dep of Object.keys(pkg[field] ?? {})) deps.add(dep);
      }
      return {
        name: entry.name,
        packageName: typeof pkg.name === 'string' && pkg.name ? pkg.name : entry.name,
        dir: entry.dir,
        kit: entry.kit,
        vitestConfig: existsSync(vitestConfig) ? vitestConfig : null,
        typeCheck: Boolean(pkg.scripts?.['type-check']),
        deps: [...deps].sort(),
      };
    })
    .sort((a, b) => (a.packageName < b.packageName ? -1 : a.packageName > b.packageName ? 1 : 0));
}

/**
 * The projects of the one Vitest run, for vitest.config.ts.
 * @param {string} frontendRoot
 * @returns {{ name: string, config: string }[]}
 */
export function listVitestProjects(frontendRoot) {
  return [
    { name: 'root', config: path.join(frontendRoot, 'vitest.root.config.ts') },
    { name: 'shell', config: path.join(frontendRoot, 'src-app', 'vitest.config.ts') },
    ...listFrontendPackages(frontendRoot)
      .filter((pkg) => pkg.vitestConfig)
      .map((pkg) => ({ name: pkg.packageName, config: /** @type {string} */ (pkg.vitestConfig) })),
  ];
}

// Paths (repo-relative, forward slashes) whose change runs everything.
const FULL_RUN = [
  // mfe-shared and the shell SDK: every MFE builds on them.
  /^studio-frontend\/src-app\/mfe_packages\/(shared|shell-sdk)\//,
  // The MFE test base and the helpers every MFE's tests import.
  /^studio-frontend\/src-app\/(vitest\.[^/]+|__test-utils__\/)/,
  // The root package: its source (dist-lib, which tests import), build
  // scripts (this file too), its own tests and every top-level config
  // (package(-lock).json, vitest.*, eslint, tsconfigs, vite, tsup).
  /^studio-frontend\/(src|scripts|__tests__)\//,
  /^studio-frontend\/[^/]+$/,
  // The kits' own lint and TypeScript configs.
  /^kits\/[^/]+$/,
  // Read at build time by the cluster form.
  /^deploy\/k8s\/studio-environments\//,
  // How the frontend is tested.
  /^\.github\/workflows\/studio-delivery\.yml$/,
];

// Paths no package reads; `root` and `shell` still run. Checked first.
const NO_PACKAGE = [
  /\.md$/,
  /^studio-frontend\/(docs|e2e|docker|\.frontx)\//,
  /^studio-frontend\/(Dockerfile[^/]*|nginx\.conf\.template|\.gitignore)$/,
];

// Shell files a package outside the shell reads: the package's name.
const SHELL_READERS = [
  // kits/ide/shell/scripts/ide-theme-tokens.ts imports the default theme.
  { path: /^studio-frontend\/src-app\/app\/themes\//, packageName: '@constructor-studio/ide-shell' },
];

// A kit's Rust crates: no package's tests read them, so they select none.
// The shell's shellNamesNoKit.test.ts does read kits/<slug>/backend/src (the
// drivers' provider ids), and `shell` always runs; the workflow's `frontend`
// filter keeps backend/src for the same reason.
const KIT_BACKEND = /^kits\/[^/]+\/(backend|e2e)\//;

/** Whether `file` is in a package folder: the core's MFEs, a kit's MFE or library folders (kits-layout). */
function inPackageFolder(/** @type {string} */ file) {
  if (/^studio-frontend\/src-app\/mfe_packages\/[^/]+\//.test(file)) return true;
  const [top, , folder, ...rest] = file.split('/');
  return top === 'kits' && rest.length > 0 && folder !== undefined && (KIT_MFE_DIR.test(folder) || KIT_LIBRARY_DIR.test(folder));
}

/**
 * @typedef {{
 *   full: boolean,
 *   reason: string,
 *   changed: string[],
 *   projects: string[],
 *   typeCheck: string[],
 * }} Scope
 *   `full`: everything runs (then `projects` and `typeCheck` list all).
 *   `changed`: the package names the files touch directly.
 *   `projects`: the Vitest projects to run, `root` and `shell` first.
 *   `typeCheck`: the package names whose `type-check` to run.
 */

/**
 * Which projects and type checks `files` need.
 * @param {string[]} files repo-relative paths (either slash), as `git diff --name-only` prints them
 * @param {FrontendPackage[]} packages listFrontendPackages's result
 * @param {string} repoRoot absolute, to place the packages' folders
 * @returns {Scope}
 */
export function selectScope(files, packages, repoRoot) {
  const all = (/** @type {string} */ reason) => ({
    full: true,
    reason,
    changed: [],
    projects: [...ALWAYS_PROJECTS, ...packages.filter((p) => p.vitestConfig).map((p) => p.packageName).sort()],
    typeCheck: packages.filter((p) => p.typeCheck).map((p) => p.packageName).sort(),
  });

  const dirs = packages.map((pkg) => ({
    pkg,
    prefix: `${path.relative(repoRoot, pkg.dir).split(path.sep).join('/')}/`,
  }));

  /** @type {Set<string>} */
  const changed = new Set();
  for (const raw of files) {
    const file = raw.trim().replace(/\\/g, '/');
    if (!file) continue;
    if (NO_PACKAGE.some((re) => re.test(file))) continue;
    if (FULL_RUN.some((re) => re.test(file))) return all(`${file} is shared by every package`);
    const owner = dirs.find(({ prefix }) => file.startsWith(prefix));
    if (owner) {
      changed.add(owner.pkg.packageName);
      continue;
    }
    if (KIT_BACKEND.test(file)) continue;
    for (const reader of SHELL_READERS) {
      if (reader.path.test(file) && packages.some((p) => p.packageName === reader.packageName)) {
        changed.add(reader.packageName);
      }
    }
    // A package folder of a package that is not there (now): removed or
    // renamed. Its dependants are unknown here.
    if (inPackageFolder(file)) {
      return all(`${file} is in a package folder with no package.json`);
    }
    // Anything else of a kit (kit.json, bridge/, ...): its packages read it.
    const kit = /^kits\/([^/]+)\//.exec(file)?.[1];
    if (kit) {
      for (const pkg of packages) if (pkg.kit === kit) changed.add(pkg.packageName);
      continue;
    }
    // Other studio-frontend files (the shell app, public/) are `shell`'s and
    // `root`'s, which always run; files outside the frontend are not ours.
  }

  // The changed packages and, transitively, every package depending on one.
  const selected = new Set(changed);
  let grew = true;
  while (grew) {
    grew = false;
    for (const pkg of packages) {
      if (selected.has(pkg.packageName)) continue;
      if (pkg.deps.some((dep) => selected.has(dep))) {
        selected.add(pkg.packageName);
        grew = true;
      }
    }
  }

  return {
    full: false,
    reason: changed.size ? 'the changed packages and their dependants' : 'no package changed',
    changed: [...changed].sort(),
    projects: [
      ...ALWAYS_PROJECTS,
      ...packages.filter((p) => p.vitestConfig && selected.has(p.packageName)).map((p) => p.packageName).sort(),
    ],
    typeCheck: packages.filter((p) => p.typeCheck && selected.has(p.packageName)).map((p) => p.packageName).sort(),
  };
}

/**
 * The step outputs of `scope` for CI's test-frontend (frontend-test-scope.mjs):
 * `full`; `vitest_args`, the `--project` words of the Test step (a full run:
 * every project but the build's readers, which run after the build);
 * `type_check_only`, the packages for `type-check:mfe --only` (empty when
 * full: all of them); `type_check_skip`, true when a selected scope has no
 * package to type-check.
 * @param {Scope} scope
 * @returns {{ full: string, vitest_args: string, type_check_only: string, type_check_skip: string }}
 */
export function scopeOutputs(scope) {
  return {
    full: String(scope.full),
    vitest_args: scope.full
      ? `--project=!${BUILD_OUTPUT_PROJECT}`
      : scope.projects.map((name) => `--project ${name}`).join(' '),
    type_check_only: scope.full ? '' : scope.typeCheck.join(','),
    type_check_skip: String(!scope.full && scope.typeCheck.length === 0),
  };
}
