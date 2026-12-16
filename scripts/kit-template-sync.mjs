#!/usr/bin/env node
// Point a kit's `mfe/package.json` at one Studio SDK (#1155).
//
//   node scripts/kit-template-sync.mjs --sdk sdk/kit-sdk.json --dir .
//   node scripts/kit-template-sync.mjs --sdk sdk/kit-sdk.json --dir . \
//     --tarballs https://github.com/<owner>/studio-web/releases/download/sdk-1/
//   node scripts/kit-template-sync.mjs --dir . --sdk \
//     https://github.com/constructorfabric/studio-web/releases/download/shell-sdk-v0.3.0/kit-sdk.json
//
// Reads the `kit-sdk.json` that `scripts/kit-sdk-pack.mjs` wrote and rewrites
// `<dir>/mfe/package.json`:
//
// - every module of `shared` is pinned to its exact version (a dependency);
// - every package of `build` is pinned to its exact version (a dev
//   dependency), `@gears-frontx/frontx-template-shell` named by its tarball;
// - `@constructor-studio/mfe-shared` is named by its tarball, at `mfe_shared`;
// - `@constructor-studio/shell-sdk` (the shared-dependency contract, the
//   build and test helpers) by its tarball, at `shell_sdk`, a dev dependency;
// - a dependency the kit lists that the mfe-shared tarball also depends on
//   (the ui-kit, lucide-react) takes mfe-shared's version, when the tarball
//   is a local file: one copy in the bundle, the one mfe-shared was written
//   against.
//
// `--tarballs` says where the two tarballs are: a directory (written as a
// `file:` path relative to `mfe/`) or a URL prefix. Without it, the directory
// `kit-sdk.json` is in, where kit-sdk-pack writes them. A module already in
// `dependencies` or `devDependencies` stays in its section.
//
// A `kit-sdk.json` of a published SDK (`shell-sdk-v*`, kit-sdk-pack's
// `--publish-as`) has `registry`: then, without `--tarballs`, the two Studio
// packages are named by their npm aliases on GitHub Packages
// (`npm:@constructorfabric/studio-mfe-shared@<v>`), mfe-shared's own
// dependencies come from `mfe_shared_dependencies`, and `<dir>/mfe/.npmrc`
// gets the scope's registry line if it has none. `--sdk` may be a URL: the
// `kit-sdk.json` attached to the SDK's GitHub release.
//
// `<dir>/kit.json` without a `studio` range gets the SDK's `studio_range`
// (the line of the Studio the SDK was packed from): the Studio versions the
// kit is built for. One it has stays.
//
// Run `npm install` in `mfe/` afterwards, so the lock file follows.

import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { gunzipSync } from 'node:zlib';

const MFE_SHARED = '@constructor-studio/mfe-shared';
const TEMPLATE_SHELL = '@gears-frontx/frontx-template-shell';
const SHELL_SDK = '@constructor-studio/shell-sdk';

function fail(message) {
  console.error(`kit-template-sync: ${message}`);
  process.exit(1);
}

/** What `.npmrc` needs to install a scope's packages from GitHub Packages.
 *  GitHub Packages asks for a token even for a public package. */
function npmrcLines(scope) {
  return [
    `${scope}:registry=https://npm.pkg.github.com`,
    '//npm.pkg.github.com/:_authToken=${NODE_AUTH_TOKEN}',
  ];
}

/** `npm:<name>@<version>` into its name and version. */
function parseAlias(spec) {
  const found = /^npm:(@[^/]+\/[^@]+)@(.+)$/.exec(spec);
  return found ? { name: found[1], version: found[2] } : null;
}

function parseArgs(argv) {
  const args = { sdk: null, dir: '.', tarballs: null };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    const value = argv[i + 1];
    if (flag === '--sdk') { args.sdk = value; i += 1; }
    else if (flag === '--dir') { args.dir = value; i += 1; }
    else if (flag === '--tarballs') { args.tarballs = value; i += 1; }
    else if (flag === '--help' || flag === '-h') {
      console.log('usage: kit-template-sync.mjs --sdk <kit-sdk.json> --dir <kit dir> [--tarballs <dir or URL prefix>]');
      process.exit(0);
    } else fail(`unknown argument ${flag}`);
  }
  if (!args.sdk) fail('--sdk <kit-sdk.json> is required');
  return args;
}

/** The file name `npm pack` gives a package: scope and name joined by `-`. */
function tarballName(name, version) {
  return `${name.replace(/^@/, '').replace('/', '-')}-${version}.tgz`;
}

const isUrl = (value) => /^[a-z][a-z0-9+.-]*:\/\//i.test(value);

const args = parseArgs(process.argv.slice(2));
let sdkPath;
let sdk;
if (isUrl(args.sdk)) {
  sdkPath = args.sdk;
  const answer = await fetch(args.sdk);
  if (!answer.ok) fail(`${args.sdk}: ${answer.status} ${answer.statusText}`);
  sdk = await answer.json();
} else {
  sdkPath = resolve(args.sdk);
  if (!existsSync(sdkPath)) fail(`${sdkPath} does not exist: run kit-sdk-pack.mjs first`);
  sdk = JSON.parse(readFileSync(sdkPath, 'utf8'));
}
const registry = sdk.registry && !args.tarballs ? sdk.registry : null;
if (registry) {
  for (const name of [MFE_SHARED, TEMPLATE_SHELL]) {
    if (!parseAlias(registry[name] ?? '')) fail(`${sdkPath}: registry has no npm alias for ${name}`);
  }
}
if (isUrl(sdkPath) && !registry && !args.tarballs) fail('--sdk is a URL of an SDK with no `registry`: give --tarballs');
for (const field of ['shared', 'build']) {
  if (typeof sdk[field] !== 'object' || sdk[field] === null) fail(`${sdkPath} has no \`${field}\``);
}
if (typeof sdk.mfe_shared !== 'string') fail(`${sdkPath} has no \`mfe_shared\``);

const mfeDir = resolve(args.dir, 'mfe');
const manifestPath = join(mfeDir, 'package.json');
if (!existsSync(manifestPath)) fail(`${manifestPath} does not exist`);
const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
manifest.dependencies ??= {};
manifest.devDependencies ??= {};

const where = args.tarballs ?? (isUrl(sdkPath) ? null : dirname(sdkPath));
/** How package.json names a tarball, and the local file when there is one. A
 *  published SDK's tarballs carry the published name and version. */
function tarball(name, version) {
  const published = sdk.registry ? parseAlias(sdk.registry[name] ?? '') : null;
  const file = published ? tarballName(published.name, published.version) : tarballName(name, version);
  if (isUrl(where)) return { spec: `${where.replace(/\/?$/, '/')}${file}`, local: null };
  const local = resolve(where, file);
  if (!existsSync(local)) console.warn(`kit-template-sync: ${local} does not exist yet`);
  const rel = relative(mfeDir, local).split('\\').join('/');
  return { spec: `file:${rel.startsWith('.') ? rel : `./${rel}`}`, local };
}

/** One file of a .tgz, as text: a plain ustar walk, so no `tar` binary is needed. */
function fileInTarball(path, wanted) {
  const data = gunzipSync(readFileSync(path));
  for (let at = 0; at + 512 <= data.length;) {
    const header = data.subarray(at, at + 512);
    if (header.every((byte) => byte === 0)) break;
    const field = (from, to) => header.subarray(from, to).toString('utf8').replace(/\0.*$/s, '');
    const name = [field(345, 500), field(0, 100)].filter(Boolean).join('/');
    const size = parseInt(field(124, 136).trim() || '0', 8);
    if (name === wanted) return data.subarray(at + 512, at + 512 + size).toString('utf8');
    at += 512 + Math.ceil(size / 512) * 512;
  }
  throw new Error(`no ${wanted}`);
}

const changes = [];
function pin(name, spec, section) {
  const home = name in manifest.devDependencies && !(name in manifest.dependencies) ? 'devDependencies' : name in manifest.dependencies ? 'dependencies' : section;
  for (const other of ['dependencies', 'devDependencies']) if (other !== home) delete manifest[other][name];
  if (manifest[home][name] !== spec) changes.push(`${name}: ${manifest[home][name] ?? '(none)'} -> ${spec}`);
  manifest[home][name] = spec;
}

for (const [name, version] of Object.entries(sdk.shared)) pin(name, version, 'dependencies');
const studioPackage = (name, version) => (registry ? { spec: registry[name], local: null } : tarball(name, version));
for (const [name, version] of Object.entries(sdk.build)) {
  pin(name, name === TEMPLATE_SHELL ? studioPackage(name, version).spec : version, 'devDependencies');
}
const shared = studioPackage(MFE_SHARED, sdk.mfe_shared);
pin(MFE_SHARED, shared.spec, 'dependencies');
// An SDK packed before the shell-sdk package has none to name.
if (typeof sdk.shell_sdk === 'string' && (!registry || parseAlias(registry[SHELL_SDK] ?? ''))) {
  pin(SHELL_SDK, studioPackage(SHELL_SDK, sdk.shell_sdk).spec, 'devDependencies');
}

// What mfe-shared itself depends on: from kit-sdk.json when published, else
// read out of its tarball.
if (registry) {
  for (const [name, version] of Object.entries(sdk.mfe_shared_dependencies ?? {})) {
    if (name === TEMPLATE_SHELL || name in sdk.shared || name in sdk.build) continue;
    if (name in manifest.dependencies || name in manifest.devDependencies) pin(name, version, 'dependencies');
  }
} else if (shared.local && existsSync(shared.local)) {
  let inner = null;
  try {
    inner = JSON.parse(fileInTarball(shared.local, 'package/package.json'));
  } catch (error) {
    console.warn(`kit-template-sync: could not read ${shared.local}: ${error.message}`);
  }
  for (const [name, version] of Object.entries(inner?.dependencies ?? {})) {
    if (name === TEMPLATE_SHELL || name in sdk.shared || name in sdk.build) continue;
    if (name in manifest.dependencies || name in manifest.devDependencies) pin(name, version, 'dependencies');
  }
}

for (const section of ['dependencies', 'devDependencies']) {
  manifest[section] = Object.fromEntries(Object.entries(manifest[section]).sort(([a], [b]) => a.localeCompare(b)));
}
writeFileSync(manifestPath, `${JSON.stringify(manifest, null, 2)}\n`);

if (registry) {
  const scope = parseAlias(registry[MFE_SHARED]).name.split('/')[0];
  const npmrc = join(mfeDir, '.npmrc');
  const had = existsSync(npmrc) ? readFileSync(npmrc, 'utf8') : '';
  const missing = npmrcLines(scope).filter((line) => !had.split(/\r?\n/).includes(line));
  if (missing.length) {
    writeFileSync(npmrc, `${had}${had && !had.endsWith('\n') ? '\n' : ''}${missing.join('\n')}\n`);
    changes.push(`${npmrc}: ${missing.length} line(s) for ${scope} on GitHub Packages`);
  }
}
const kitJsonPath = resolve(args.dir, 'kit.json');
if (typeof sdk.studio_range === 'string' && existsSync(kitJsonPath)) {
  const kitJson = JSON.parse(readFileSync(kitJsonPath, 'utf8'));
  if (kitJson.studio === undefined) {
    kitJson.studio = sdk.studio_range;
    writeFileSync(kitJsonPath, `${JSON.stringify(kitJson, null, 2)}\n`);
    changes.push(`${kitJsonPath}: studio ${sdk.studio_range}`);
  }
}
console.log(`kit-template-sync: ${manifestPath}: kit_api ${sdk.kit_api}, ${changes.length} change(s)`);
for (const change of changes) console.log(`  ${change}`);
