// Where the portal's MFE packages are: the one list every build script reads.
//
// * `src-app/mfe_packages/<name>/` -- the core's MFEs (and `shared`), and a
//   kit's MFE that has not moved to its kit's folder yet; named by the folder.
// * `../kits/<slug>/mfe/` -- a kit's MFE in the kit's own folder (the kit/core
//   boundary in the tree), named by its package.json without the scope
//   (`@constructor-studio/spec-graph-mfe` is `spec-graph-mfe`). The name is
//   what a kit.json screen's `mfe` says, and the remote's URL segment
//   (`/mfes/<name>/`), so moving a package keeps both.
// * `../kits/<slug>/mfe-<part>/` -- a further package of the same kit, beside
//   `mfe/` (`kits/delivery/mfe-releases` is `releases-mfe`): a kit that came
//   with two whole packages keeps both, so each keeps its name, remote and
//   GTS ids. A screen carved out of a shared package joins its kit's `mfe/`.
//
// All are npm workspaces of studio-frontend (package.json `workspaces`), and
// so are a kit's library packages, which are no MFE (`listKitLibraries`):
//
// * `../kits/<slug>/shell/` -- the kit's part in the shell, a module the shell
//   runs at start (`src/index.ts`, collected by `main.tsx`) to fill its ports;
// * `../kits/<slug>/shared/` -- the kit's code other packages import: its own
//   MFEs, the MFEs of kits that require it (kit.json `requires`), and, where
//   the import rule's allowlist says so, a core MFE
//   (src-app/app/kitImports.test.ts).

import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

/**
 * @typedef {{ name: string, dir: string, kit: string | null }} MfePackage
 *   `kit` is the kit's slug for a package in `kits/<slug>/mfe` or
 *   `kits/<slug>/mfe-<part>`, else null.
 */

/** A kit's MFE package folder: `mfe`, or `mfe-<part>` for a further one. */
export const KIT_MFE_DIR = /^mfe(-[a-z0-9][a-z0-9-]*)?$/;

/**
 * Every MFE package folder, sorted by name. `frontendRoot` is studio-frontend.
 * A folder without a package.json is left out.
 * @param {string} frontendRoot
 * @returns {MfePackage[]}
 */
export function listMfePackages(frontendRoot) {
  /** @type {MfePackage[]} */
  const out = [];
  const core = join(frontendRoot, 'src-app', 'mfe_packages');
  if (existsSync(core)) {
    for (const entry of readdirSync(core, { withFileTypes: true })) {
      if (!entry.isDirectory() || entry.name.startsWith('.')) continue;
      const dir = join(core, entry.name);
      if (!existsSync(join(dir, 'package.json'))) continue;
      out.push({ name: entry.name, dir, kit: null });
    }
  }
  const kits = resolve(frontendRoot, '..', 'kits');
  if (existsSync(kits)) {
    for (const entry of readdirSync(kits, { withFileTypes: true })) {
      if (!entry.isDirectory() || entry.name.startsWith('.') || entry.name === 'node_modules') continue;
      const kitDir = join(kits, entry.name);
      for (const part of readdirSync(kitDir, { withFileTypes: true })) {
        if (!part.isDirectory() || !KIT_MFE_DIR.test(part.name)) continue;
        const dir = join(kitDir, part.name);
        const pkgJson = join(dir, 'package.json');
        if (!existsSync(pkgJson)) continue;
        const { name } = JSON.parse(readFileSync(pkgJson, 'utf-8'));
        if (typeof name !== 'string' || !name) {
          throw new Error(`${pkgJson}: no "name"`);
        }
        out.push({ name: name.split('/').pop(), dir, kit: entry.name });
      }
    }
  }
  const seen = new Set();
  for (const p of out) {
    if (seen.has(p.name)) throw new Error(`two MFE packages are named ${p.name}`);
    seen.add(p.name);
  }
  return out.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
}

/** A kit's library package folder: its part in the shell, or its shared code. */
export const KIT_LIBRARY_DIR = /^(shell|shared)$/;

/**
 * Every kit library package (`kits/<slug>/shell`, `kits/<slug>/shared`),
 * sorted by name: a
 * workspace with a package.json, not an MFE, so no build script reads it as
 * one. `name` is the package's name without the scope
 * (`@constructor-studio/ide-shell` is `ide-shell`). `frontendRoot` is
 * studio-frontend.
 * @param {string} frontendRoot
 * @returns {MfePackage[]}
 */
export function listKitLibraries(frontendRoot) {
  /** @type {MfePackage[]} */
  const out = [];
  const kits = resolve(frontendRoot, '..', 'kits');
  if (!existsSync(kits)) return out;
  for (const entry of readdirSync(kits, { withFileTypes: true })) {
    if (!entry.isDirectory() || entry.name.startsWith('.') || entry.name === 'node_modules') continue;
    const kitDir = join(kits, entry.name);
    for (const part of readdirSync(kitDir, { withFileTypes: true })) {
      if (!part.isDirectory() || !KIT_LIBRARY_DIR.test(part.name)) continue;
      const dir = join(kitDir, part.name);
      const pkgJson = join(dir, 'package.json');
      if (!existsSync(pkgJson)) continue;
      const { name } = JSON.parse(readFileSync(pkgJson, 'utf-8'));
      if (typeof name !== 'string' || !name) {
        throw new Error(`${pkgJson}: no "name"`);
      }
      out.push({ name: name.split('/').pop(), dir, kit: entry.name });
    }
  }
  return out.sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0));
}

/**
 * Every built-in kit's `kit.json`, sorted by path: the registry's
 * `studio-backend/src/kit_registry/builtin/<slug>.kit.json`, and a moved
 * kit's `kits/<slug>/kit.json`. `frontendRoot` is studio-frontend.
 * @param {string} frontendRoot
 * @returns {string[]}
 */
export function listKitManifests(frontendRoot) {
  const out = [];
  const builtin = resolve(frontendRoot, '..', 'studio-backend', 'src', 'kit_registry', 'builtin');
  if (existsSync(builtin)) {
    for (const f of readdirSync(builtin)) {
      if (f.endsWith('.kit.json')) out.push(join(builtin, f));
    }
  }
  const kits = resolve(frontendRoot, '..', 'kits');
  if (existsSync(kits)) {
    for (const entry of readdirSync(kits)) {
      const manifest = join(kits, entry, 'kit.json');
      if (existsSync(manifest)) out.push(manifest);
    }
  }
  return out.sort();
}
