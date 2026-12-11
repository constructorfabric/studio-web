#!/usr/bin/env node
// Pack a kit into the tree a Studio shelf reads (#1154): `kit.json` at the
// root and each built micro-frontend in `mfe/<package>/`, nothing else.
//
//   node scripts/kit-pack.mjs --kit kits/vendor-code --out /tmp/vendor-code-dist
//   node scripts/kit-pack.mjs --kit . --out dist-kit --mfe vendor-code=mfe/dist
//
// The output is what a kit repository publishes, by commit, on its `kit-dist`
// branch (scripts/kit-publish.sh, the reusable workflow
// .github/workflows/kit-publish.yml): an organization's or the platform's
// shelf is pointed at that branch and pins the commit, so the built bundle is
// read exactly as it was packed, and the kit's sources never carry `dist/`.
//
// Each `--mfe <package>=<dir>` names a built bundle: what `vite build` with
// Module Federation and frontxMfGts writes (`mfe-manifest.json`,
// `remoteEntry.js`, `assets/`, ...). Without `--mfe`, a kit with one
// `mfe/package.json` packs `mfe/dist` under the kit's slug, as the kits in
// this repository are laid out. `kit.json`'s `mfe` is written from what is
// packed, and `kit_api` defaults to 1.
//
// The pack refuses what Studio would refuse later: no `kit.json`, a package
// name the bundle route does not serve, a bundle with no FrontX manifest or
// remote entry, an HTML page or hidden file inside a bundle (the route never
// serves them, so they are left out), a file over 16 MiB.
//
// The pack also records which versions of the shell's shared modules
// (`studio-frontend/src-app/app/mfe/kitSharedModules.json`) each bundle was
// built against, read from the installed `node_modules/<module>/package.json`
// beside the bundle's package, else from an exact version in its
// package.json: `kit_shared: {module: version}` in the packed `kit.json` and
// at the top of each packed `mfe-manifest.json`, which the backend hands the
// shell as it is. The shell refuses a bundle built against another major (for
// 0.x, another minor) of a module it shares (`runtimeKits.ts`).

import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const MAX_FILE_BYTES = 16 * 1024 * 1024;
const PACKAGE = /^[a-z0-9][a-z0-9_-]*$/;
const MAX_PACKAGES = 16;
const SHARED_LIST = resolve(
  dirname(fileURLToPath(import.meta.url)),
  '..', 'studio-frontend', 'src-app', 'app', 'mfe', 'kitSharedModules.json',
);
const EXACT = /^=?v?(\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.+-]*)?)$/;

function fail(message) {
  console.error(`kit-pack: ${message}`);
  process.exit(1);
}

function parseArgs(argv) {
  const args = { kit: '.', out: null, mfe: [] };
  for (let i = 0; i < argv.length; i += 1) {
    const flag = argv[i];
    const value = argv[i + 1];
    if (flag === '--kit') { args.kit = value; i += 1; }
    else if (flag === '--out') { args.out = value; i += 1; }
    else if (flag === '--mfe') { args.mfe.push(value); i += 1; }
    else if (flag === '--help' || flag === '-h') {
      console.log('usage: kit-pack.mjs --kit <dir> --out <dir> [--mfe <package>=<built dir>]...');
      process.exit(0);
    } else fail(`unknown argument ${flag}`);
  }
  if (!args.out) fail('--out <dir> is required');
  return args;
}

function walk(dir) {
  const out = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...walk(path));
    else if (entry.isFile()) out.push(path);
  }
  return out;
}

/** What the bundle route would not serve, left out of the pack. */
function skipped(rel) {
  const parts = rel.split(/[\\/]/);
  return parts.some((p) => p.startsWith('.')) || /\.html?$/i.test(rel);
}

/** The modules the shell shares; null when the list is not beside this script. */
function sharedModules() {
  if (!existsSync(SHARED_LIST)) return null;
  return JSON.parse(readFileSync(SHARED_LIST, 'utf8'));
}

/** The package a bundle was built from: the nearest package.json at or above it, within the kit. */
function packageDirOf(bundleDir, kitDir) {
  for (let dir = bundleDir; ; dir = dirname(dir)) {
    if (existsSync(join(dir, 'package.json'))) return dir;
    if (dir === kitDir || dirname(dir) === dir) return null;
  }
}

function readJson(path) {
  try {
    return JSON.parse(readFileSync(path, 'utf8'));
  } catch {
    return null;
  }
}

/**
 * The version of each shared module the package in `pkgDir` builds against:
 * the installed one, found as Node finds it (walking up `node_modules`), else
 * an exact version its package.json pins. A module found neither way is left
 * out.
 */
function builtAgainst(pkgDir, modules) {
  const manifest = readJson(join(pkgDir, 'package.json')) ?? {};
  const declared = { ...manifest.devDependencies, ...manifest.peerDependencies, ...manifest.dependencies };
  const out = {};
  for (const name of modules) {
    let version = null;
    for (let dir = pkgDir; ; dir = dirname(dir)) {
      const installed = readJson(join(dir, 'node_modules', name, 'package.json'));
      if (installed?.version) {
        version = installed.version;
        break;
      }
      if (dirname(dir) === dir) break;
    }
    if (!version && typeof declared[name] === 'string') version = EXACT.exec(declared[name].trim())?.[1] ?? null;
    if (version) out[name] = version;
  }
  return out;
}

const args = parseArgs(process.argv.slice(2));
const kitDir = resolve(args.kit);
const manifestPath = join(kitDir, 'kit.json');
if (!existsSync(manifestPath)) fail(`${manifestPath} does not exist`);
let manifest;
try {
  manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
} catch (e) {
  fail(`kit.json does not read: ${e.message}`);
}
if (typeof manifest.slug !== 'string' || !PACKAGE.test(manifest.slug)) {
  fail('kit.json needs a lowercase `slug`');
}

let bundles = args.mfe.map((spec) => {
  const at = spec.indexOf('=');
  if (at < 1) fail(`--mfe takes <package>=<dir>, not ${spec}`);
  return { name: spec.slice(0, at), dir: resolve(kitDir, spec.slice(at + 1)) };
});
if (bundles.length === 0 && existsSync(join(kitDir, 'mfe', 'package.json'))) {
  bundles = [{ name: manifest.slug, dir: join(kitDir, 'mfe', 'dist') }];
}
if (bundles.length > MAX_PACKAGES) fail(`at most ${MAX_PACKAGES} bundles, not ${bundles.length}`);

const out = resolve(args.out);
if (out === kitDir) fail('--out must not be the kit itself');
rmSync(out, { recursive: true, force: true });
mkdirSync(out, { recursive: true });

const packed = [];
const modules = bundles.length > 0 ? sharedModules() : null;
if (bundles.length > 0 && !modules) {
  console.warn(`kit-pack: ${SHARED_LIST} is missing: the pack records no kit_shared, and the shell does not check the bundle's shared versions`);
}
/** `kit_shared` of the whole kit: every bundle's, which must agree. */
const kitShared = {};
for (const { name, dir } of bundles) {
  if (!PACKAGE.test(name)) fail(`\`${name}\` is not a package name the bundle route serves (${PACKAGE})`);
  if (!existsSync(dir) || !statSync(dir).isDirectory()) fail(`${dir} is not a built bundle: run its build first`);
  for (const needed of ['mfe-manifest.json', 'remoteEntry.js']) {
    if (!existsSync(join(dir, needed))) fail(`${dir} has no ${needed}: not a FrontX Module Federation build`);
  }
  const target = join(out, 'mfe', name);
  let files = 0;
  for (const file of walk(dir)) {
    const rel = relative(dir, file);
    if (skipped(rel)) continue;
    const size = statSync(file).size;
    if (size > MAX_FILE_BYTES) fail(`${rel} in ${name} is ${size} bytes; a bundle file is at most ${MAX_FILE_BYTES}`);
    mkdirSync(join(target, rel, '..'), { recursive: true });
    cpSync(file, join(target, rel));
    files += 1;
  }
  packed.push(`mfe/${name}`);
  console.log(`kit-pack: mfe/${name}: ${files} files`);

  if (modules) {
    const pkgDir = packageDirOf(dir, kitDir);
    const versions = pkgDir ? builtAgainst(pkgDir, modules) : {};
    for (const [module, version] of Object.entries(versions)) {
      if (kitShared[module] && kitShared[module] !== version) {
        fail(`bundles of one kit are built against ${module} ${kitShared[module]} and ${version}; build them against one SDK`);
      }
      kitShared[module] = version;
    }
    const bundleManifest = join(target, 'mfe-manifest.json');
    const parsed = readJson(bundleManifest);
    if (!parsed) fail(`${name}/mfe-manifest.json is not JSON`);
    writeFileSync(bundleManifest, `${JSON.stringify({ ...parsed, kit_shared: versions })}\n`);
    console.log(`kit-pack: mfe/${name}: built against ${Object.keys(versions).length} shared modules`);
  }
}

const written = { ...manifest, mfe: packed, kit_api: manifest.kit_api ?? 1 };
if (packed.length === 0) delete written.mfe;
if (modules && packed.length > 0) written.kit_shared = kitShared;
else delete written.kit_shared;
writeFileSync(join(out, 'kit.json'), `${JSON.stringify(written, null, 2)}\n`);
for (const extra of ['README.md', 'LICENSE']) {
  if (existsSync(join(kitDir, extra))) cpSync(join(kitDir, extra), join(out, extra));
}
console.log(`kit-pack: ${manifest.slug} ${manifest.version ?? ''} -> ${out}`);
