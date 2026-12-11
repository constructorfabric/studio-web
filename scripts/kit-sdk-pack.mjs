#!/usr/bin/env node
// The Studio SDK a kit in its own repository builds against (#1155).
//
//   node scripts/kit-sdk-pack.mjs --out dist-sdk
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
// - `kit-sdk.json`: the contract a kit's bundle is built for. `kit_api` is the
//   backend's `KIT_API` (`kit.json`'s `kit_api`); `shared` the modules the
//   shell provides at run time, each at the version the portal is built with,
//   which a kit must leave external (`rollupOptions.external`) and pin to the
//   same version; `build` the build plugins the portal's MFEs use.
//
// Where the files are published (a release of this repository, a package
// registry) is the publisher's choice; the files are the same.

import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const frontend = join(root, 'studio-frontend');
const sharedPackage = join(frontend, 'src-app', 'mfe_packages', 'shared');

/** The modules the shell provides a kit's bundle at run time: the list every
 *  portal MFE and the hello-kit example externalize. One list, which the
 *  shell's load-time check (`runtimeKits.ts`) and `kit-pack.mjs` read too. */
export const SHARED_MODULES = JSON.parse(
  readFileSync(join(frontend, 'src-app', 'app', 'mfe', 'kitSharedModules.json'), 'utf8'),
);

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

function installed(lock, name) {
  if (name === TEMPLATE_SHELL) {
    return JSON.parse(readFileSync(join(frontend, 'package.json'), 'utf8')).version;
  }
  const entry = lock.packages?.[`node_modules/${name}`];
  if (!entry?.version) throw new Error(`${name} is not in studio-frontend/package-lock.json`);
  return entry.version;
}

const outArg = process.argv.indexOf('--out');
if (outArg < 0 || !process.argv[outArg + 1]) {
  console.error('usage: kit-sdk-pack.mjs --out <dir>');
  process.exit(1);
}
const out = resolve(process.argv[outArg + 1]);
mkdirSync(out, { recursive: true });

const lock = JSON.parse(readFileSync(join(frontend, 'package-lock.json'), 'utf8'));
const sdk = {
  kit_api: kitApi(),
  shared: Object.fromEntries(SHARED_MODULES.map((m) => [m, installed(lock, m)])),
  build: Object.fromEntries(BUILD_PACKAGES.map((m) => [m, installed(lock, m)])),
  mfe_shared: JSON.parse(readFileSync(join(sharedPackage, 'package.json'), 'utf8')).version,
};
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
  const parsed = JSON.parse(original);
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
  ['build plugin', frontend, ['run', 'build:package']],
]) {
  if (prepare) run(prepare, cwd);
  console.log(`kit-sdk-pack: ${label}: ${join(out, pack(cwd))}`);
}
console.log(`kit-sdk-pack: ${join(out, 'kit-sdk.json')} (kit_api ${sdk.kit_api})`);
