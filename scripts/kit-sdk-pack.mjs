#!/usr/bin/env node
// The Studio SDK a kit in its own repository builds against (#1155).
//
//   node scripts/kit-sdk-pack.mjs --out dist-sdk
//   node scripts/kit-sdk-pack.mjs --out dist-sdk --publish-as 0.3.0 [--scope @constructorfabric]
//
// Writes into --out:
//
// - `constructor-studio-mfe-shared-<version>.tgz`: `@constructor-studio/
//   mfe-shared` as an npm package (its TypeScript sources, as the portal's own
//   MFEs import it; it travels inside a kit's bundle). A kit's package.json
//   names the file or the URL it is published at.
// - `gears-frontx-frontx-template-shell-<version>.tgz`: the portal's own
//   package, for its build plugin (`@gears-frontx/frontx-template-shell/
//   build/mf-gts`, which writes a bundle's `mfe-manifest.json`). Built first
//   (`npm run build:package`), so studio-frontend's dependencies must be
//   installed (`npm ci`).
// - `constructor-studio-shell-sdk-<version>.tgz`: `@constructor-studio/
//   shell-sdk`, the shared-dependency contract, the `studio` range of
//   kit.json, and the build and test helpers (its README.md).
// - `kit-sdk.json`: the contract a kit's bundle is built for. `kit_api` is the
//   backend's `KIT_API` (`kit.json`'s `kit_api`); `studio_version` the
//   backend's version, which a kit's `studio` range must admit, and
//   `studio_range` the range a kit built now names by default; `shared` the
//   modules the shell provides at run time, each at the version the portal is
//   built with, which a kit must leave external (`rollupOptions.external`) and
//   pin to the same version, and `shared_ranges` the versions the shell admits
//   of each (the shell SDK's contract); `build` the build plugins the portal's
//   MFEs use.
//
// `--publish-as <version>` packs the three packages for GitHub Packages, which
// takes a package only under the scope of the repository's owner
// (`--scope`, default `@constructorfabric`): `@constructor-studio/mfe-shared`
// becomes `<scope>/studio-mfe-shared`, `@constructor-studio/shell-sdk`
// `<scope>/studio-shell-sdk` and the portal's package
// `<scope>/studio-frontx-template-shell`, all at <version>, with
// `publishConfig` pointing at npm.pkg.github.com. A kit installs them under
// their usual names through npm aliases
// (`"@constructor-studio/mfe-shared": "npm:<scope>/studio-mfe-shared@<version>"`),
// so its sources import what the portal's MFEs import. `kit-sdk.json` then
// carries `sdk_version` and `registry`: those specs, which
// `kit-template-sync.mjs` writes into a kit's package.json, and mfe-shared's
// own dependencies (`mfe_shared_dependencies`), so the sync can align them
// without the tarball. The tag workflow `.github/workflows/shell-sdk-publish.yml`
// runs it and publishes; without the flag, the tarballs are for `file:` or
// URL use and nothing is renamed.

import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const frontend = join(root, 'studio-frontend');
const sharedPackage = join(frontend, 'src-app', 'mfe_packages', 'shared');
const shellSdkPackage = join(frontend, 'src-app', 'mfe_packages', 'shell-sdk');

/** The shell SDK's shared-dependency contract: the modules the shell provides
 *  a kit's bundle at run time, and the versions it admits of each. One list,
 *  which the shell's load-time check (`kitShared.ts`), every MFE's build and
 *  `kit-pack.mjs` read too. */
const contract = await import(pathToFileURL(join(shellSdkPackage, 'contract.js')).href);
const { defaultStudioRange } = await import(pathToFileURL(join(shellSdkPackage, 'studio-range.js')).href);
export const SHARED_MODULES = [...contract.SHARED_MODULES];
export const SHARED_RANGES = { ...contract.SHARED_SINGLETONS };

/** The Studio packages a kit takes, by their names in this repository. */
const MFE_SHARED = '@constructor-studio/mfe-shared';
const SHELL_SDK = '@constructor-studio/shell-sdk';

/** The portal itself, as a package: what carries the build plugin. */
const TEMPLATE_SHELL = '@gears-frontx/frontx-template-shell';

const BUILD_PACKAGES = [
  '@gears-frontx/frontx-template-shell',
  '@module-federation/vite',
  'vite',
  '@vitejs/plugin-react',
];

function kitApi() {
  const source = readFileSync(join(root, 'studio-backend', 'src', 'kit_registry', 'manifest.rs'), 'utf8');
  const found = /pub const KIT_API: u32 = (\d+);/.exec(source);
  if (!found) throw new Error('KIT_API is not in kit_registry/manifest.rs');
  return Number(found[1]);
}

/** The backend's version (`cf-studio-backend`): what a kit's `studio` range is held against. */
function studioVersion() {
  const source = readFileSync(join(root, 'studio-backend', 'Cargo.toml'), 'utf8');
  const found = /^\[package\][^[]*?^version\s*=\s*"([^"]+)"/ms.exec(source);
  if (!found) throw new Error('no [package] version in studio-backend/Cargo.toml');
  return found[1];
}

function installed(lock, name) {
  if (name === TEMPLATE_SHELL) {
    return JSON.parse(readFileSync(join(frontend, 'package.json'), 'utf8')).version;
  }
  const entry = lock.packages?.[`node_modules/${name}`];
  if (!entry?.version) throw new Error(`${name} is not in studio-frontend/package-lock.json`);
  return entry.version;
}

/** The GitHub Packages registry: npm packages under the owner's scope. */
export const GITHUB_REGISTRY = 'https://npm.pkg.github.com';
const REPOSITORY = 'https://github.com/constructorfabric/studio-web.git';

/** The published name of each package a kit takes from Studio. */
export function publishedName(scope, name) {
  const base = {
    [MFE_SHARED]: 'studio-mfe-shared',
    [SHELL_SDK]: 'studio-shell-sdk',
    [TEMPLATE_SHELL]: 'studio-frontx-template-shell',
  }[name];
  if (!base) throw new Error(`${name} is not an SDK package`);
  return `${scope}/${base}`;
}

/** The npm alias a kit names a published SDK package by. */
export const aliasSpec = (scope, name, version) => `npm:${publishedName(scope, name)}@${version}`;

/**
 * The package.json a package is published with: renamed into `scope`, at
 * `version`, public, pointed at GitHub Packages, with what only this
 * repository's install needs (workspaces, overrides, install hooks) taken out
 * and a dependency on another SDK package named by its alias.
 */
export function publishedManifest(manifest, { scope, version, directory }) {
  const next = { ...manifest, name: publishedName(scope, manifest.name), version };
  delete next.private;
  delete next.workspaces;
  delete next.overrides;
  next.publishConfig = { registry: GITHUB_REGISTRY };
  next.repository = { type: 'git', url: REPOSITORY, directory };
  if (next.dependencies?.[TEMPLATE_SHELL]) {
    next.dependencies = { ...next.dependencies, [TEMPLATE_SHELL]: aliasSpec(scope, TEMPLATE_SHELL, version) };
  }
  return next;
}

function argument(flag) {
  const at = process.argv.indexOf(flag);
  return at < 0 ? null : process.argv[at + 1] ?? null;
}

const SEMVER = /^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/;

// Run as a script, not when a test imports the helpers above.
if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) main();

function main() {
  const outArg = argument('--out');
  if (!outArg) {
    console.error('usage: kit-sdk-pack.mjs --out <dir> [--publish-as <version>] [--scope <@scope>]');
    process.exit(1);
  }
  const publishAs = argument('--publish-as');
  const scope = argument('--scope') ?? '@constructorfabric';
  if (publishAs !== null && !SEMVER.test(publishAs)) {
    console.error(`kit-sdk-pack: --publish-as ${publishAs} is not a version`);
    process.exit(1);
  }
  if (!/^@[a-z0-9-]+$/.test(scope)) {
    console.error(`kit-sdk-pack: --scope ${scope} is not an npm scope`);
    process.exit(1);
  }
  const out = resolve(outArg);
  mkdirSync(out, { recursive: true });

  const lock = JSON.parse(readFileSync(join(frontend, 'package-lock.json'), 'utf8'));
  const studio = studioVersion();
  const sdk = {
    kit_api: kitApi(),
    studio_version: studio,
    studio_range: defaultStudioRange(studio),
    shared: Object.fromEntries(SHARED_MODULES.map((m) => [m, installed(lock, m)])),
    shared_ranges: SHARED_RANGES,
    build: Object.fromEntries(BUILD_PACKAGES.map((m) => [m, installed(lock, m)])),
    mfe_shared: publishAs ?? JSON.parse(readFileSync(join(sharedPackage, 'package.json'), 'utf8')).version,
    shell_sdk: publishAs ?? JSON.parse(readFileSync(join(shellSdkPackage, 'package.json'), 'utf8')).version,
  };
  for (const [module, version] of Object.entries(sdk.shared)) {
    if (!contract.satisfies(version, SHARED_RANGES[module])) {
      throw new Error(`the portal is built with ${module} ${version}, outside the contract's ${SHARED_RANGES[module]}`);
    }
  }
  if (publishAs) {
    sdk.sdk_version = publishAs;
    sdk.registry = {
      [MFE_SHARED]: aliasSpec(scope, MFE_SHARED, publishAs),
      [SHELL_SDK]: aliasSpec(scope, SHELL_SDK, publishAs),
      [TEMPLATE_SHELL]: aliasSpec(scope, TEMPLATE_SHELL, publishAs),
    };
    sdk.mfe_shared_dependencies = JSON.parse(readFileSync(join(sharedPackage, 'package.json'), 'utf8')).dependencies ?? {};
  }
  writeFileSync(join(out, 'kit-sdk.json'), `${JSON.stringify(sdk, null, 2)}\n`);

  function run(args, cwd) {
    return execFileSync('npm', args, { cwd, encoding: 'utf8', shell: process.platform === 'win32' });
  }

  // npm packs a private package too; it only refuses to publish one.
  /**
   * Pack `cwd` with its install-time scripts taken out of the packed
   * package.json: the portal's `postinstall` links this repository's kits and
   * names a script the package does not carry, so npm 10 would fail a kit's
   * install on it. The file is put back however the pack ends.
   */
  function pack(cwd) {
    const manifest = join(cwd, 'package.json');
    const original = readFileSync(manifest, 'utf8');
    let parsed = JSON.parse(original);
    if (publishAs) {
      const directory = relative(root, cwd).split('\\').join('/');
      parsed = publishedManifest(parsed, { scope, version: publishAs, directory });
    }
    for (const hook of ['preinstall', 'install', 'postinstall', 'prepare']) delete parsed.scripts?.[hook];
    writeFileSync(manifest, `${JSON.stringify(parsed, null, 2)}\n`);
    try {
      // npm 10 answers a list, npm 11 an object keyed by package name.
      const answer = JSON.parse(run(['pack', '--json', '--ignore-scripts', '--pack-destination', out], cwd));
      return (Array.isArray(answer) ? answer : Object.values(answer))[0].filename;
    } finally {
      writeFileSync(manifest, original);
    }
  }

  for (const [label, cwd, prepare] of [
    ['mfe-shared', sharedPackage, null],
    ['shell-sdk', shellSdkPackage, null],
    ['build plugin', frontend, ['run', 'build:package']],
  ]) {
    if (prepare) run(prepare, cwd);
    console.log(`kit-sdk-pack: ${label}: ${join(out, pack(cwd))}`);
  }
  console.log(`kit-sdk-pack: ${join(out, 'kit-sdk.json')} (kit_api ${sdk.kit_api}${publishAs ? `, ${scope} ${publishAs}` : ''})`);
}
