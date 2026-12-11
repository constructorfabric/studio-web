#!/usr/bin/env node
// Point a kit's `mfe/package.json` at one Studio SDK (#1155).
//
//   node scripts/kit-template-sync.mjs --sdk sdk/kit-sdk.json --dir .
//   node scripts/kit-template-sync.mjs --sdk sdk/kit-sdk.json --dir . \
//     --tarballs https://github.com/<owner>/studio-web/releases/download/sdk-1/
//
// Reads the `kit-sdk.json` that `scripts/kit-sdk-pack.mjs` wrote and rewrites
// `<dir>/mfe/package.json`:
//
// - every module of `shared` is pinned to its exact version (a dependency);
// - every package of `build` is pinned to its exact version (a dev
//   dependency), `@gears-frontx/frontx-template-shell` named by its tarball;
// - `@constructor-studio/mfe-shared` is named by its tarball, at `mfe_shared`;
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
// Run `npm install` in `mfe/` afterwards, so the lock file follows.

import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { gunzipSync } from 'node:zlib';

const MFE_SHARED = '@constructor-studio/mfe-shared';
const TEMPLATE_SHELL = '@gears-frontx/frontx-template-shell';

function fail(message) {
  console.error(`kit-template-sync: ${message}`);
  process.exit(1);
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
const sdkPath = resolve(args.sdk);
if (!existsSync(sdkPath)) fail(`${sdkPath} does not exist: run kit-sdk-pack.mjs first`);
const sdk = JSON.parse(readFileSync(sdkPath, 'utf8'));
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

const where = args.tarballs ?? dirname(sdkPath);
/** How package.json names a tarball, and the local file when there is one. */
function tarball(name, version) {
  const file = tarballName(name, version);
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
for (const [name, version] of Object.entries(sdk.build)) {
  pin(name, name === TEMPLATE_SHELL ? tarball(name, version).spec : version, 'devDependencies');
}
const shared = tarball(MFE_SHARED, sdk.mfe_shared);
pin(MFE_SHARED, shared.spec, 'dependencies');

// What mfe-shared itself depends on, read out of its tarball.
if (shared.local && existsSync(shared.local)) {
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
console.log(`kit-template-sync: ${manifestPath}: kit_api ${sdk.kit_api}, ${changes.length} change(s)`);
for (const change of changes) console.log(`  ${change}`);
