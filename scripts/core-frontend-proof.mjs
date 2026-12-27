#!/usr/bin/env node
// The proof that the core's frontend builds with no kit's frontend in the
// tree (docs/design/core-names-no-kit.md §1.3): copy the repository's
// studio-frontend/ and kits/ into a scratch folder without the kits' MFE
// packages (`kits/<slug>/mfe`, `kits/<slug>/mfe-<part>`) and their shell
// modules (`kits/<slug>/shell`), then run the frontend's own `npm run build`
// there and check that
//
//   1. the build passes: the root package, every MFE package left (the core's
//      own, under src-app/mfe_packages/), the manifests and the shell;
//   2. the generated MFE manifests name no kit's MFE package.
//
// The kits' library packages (`kits/<slug>/shared`) stay: the core's MFEs
// still import some of them, as the import rule's allowlist says
// (studio-frontend/src-app/app/kitImports.allowlist.txt); when it is empty,
// they can go from the copy too. Each kit's kit.json stays: it is data the
// build reads, not code.
//
// The copy takes the working tree's tracked and untracked (not ignored)
// files, so a change not yet committed is proven too. It does not install:
// its node_modules mirrors studio-frontend/node_modules, each third-party
// package a link to the installed one, each workspace package a link into the
// copy, and a link to a package the copy does not have (a kit's MFE) left
// out. So run `npm ci` in studio-frontend/ first, as CI's test-frontend does.
//
// Usage, from the repository root:
//
//   node scripts/core-frontend-proof.mjs [--keep]
//
//   --keep   leave the scratch folder for a look (it is printed)
//
// Environment:
//   CORE_FRONTEND_PROOF_DIR  the scratch folder (default: a new one under the
//                            system's temporary folder); it must not exist
//
// The exit status is 1 when a check failed; the step summary says how it went.

import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { KIT_LIBRARY_FOLDERS, KIT_MFE_DIR, listMfePackages } from '../studio-frontend/scripts/lib/kits-layout.mjs';

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const FRONTEND = path.join(ROOT, 'studio-frontend');
const KEEP = process.argv.includes('--keep');

/** What the build reads outside studio-frontend/ and kits/: the Studio version, the registry's kit.json files. */
const ALSO_COPIED = ['studio-backend/Cargo.toml', 'studio-backend/src/kit_registry/builtin'];

/** A kit folder the copy leaves out: its MFE packages and its part in the shell. */
const LEFT_OUT = (folder) => KIT_MFE_DIR.test(folder) || folder === 'shell';

const failures = [];
const fail = (check, what) => {
  failures.push(`${check}: ${what}`);
  console.error(`FAIL ${check}: ${what}`);
};

function finish() {
  const title = 'Core frontend proof (no kit MFE in the tree)';
  if (failures.length === 0) {
    console.log(`${title}: passed`);
    if (process.env.GITHUB_STEP_SUMMARY) fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, `### ${title}: passed\n`);
  } else {
    console.log(`${failures.length} check(s) failed:`);
    for (const f of failures) console.log(`  - ${f}`);
    if (process.env.GITHUB_STEP_SUMMARY) {
      fs.appendFileSync(
        process.env.GITHUB_STEP_SUMMARY,
        `### ${title}: ${failures.length} failed\n\n${failures.map((f) => `- ${f}`).join('\n')}\n`,
      );
    }
    process.exitCode = 1;
  }
}

/** The files to copy, relative to the root and spelled with `/`: tracked and untracked, ignored ones aside. */
function filesToCopy() {
  const listed = spawnSync(
    'git',
    ['ls-files', '-z', '--cached', '--others', '--exclude-standard', '--', 'studio-frontend', 'kits', ...ALSO_COPIED],
    { cwd: ROOT, encoding: 'utf8', maxBuffer: 256 * 1024 * 1024 },
  );
  if (listed.status !== 0) throw new Error(`git ls-files failed: ${listed.stderr}`);
  return listed.stdout
    .split('\0')
    .filter(Boolean)
    .filter((file) => {
      const parts = file.split('/');
      return !(parts[0] === 'kits' && parts.length > 3 && LEFT_OUT(parts[2]));
    })
    // A deleted file still listed as tracked is not in the working tree.
    .filter((file) => fs.existsSync(path.join(ROOT, file)));
}

const links = [];
/** A directory link: a junction on Windows, which needs no privilege. */
function link(target, at) {
  fs.symlinkSync(target, at, process.platform === 'win32' ? 'junction' : 'dir');
  links.push(at);
}

const inside = (child, parent) => {
  const rel = path.relative(parent, child);
  return rel !== '' && !rel.startsWith('..') && !path.isAbsolute(rel);
};

/**
 * One entry of the installed node_modules, in the copy's: a workspace
 * package (a link into the repository) points into the copy, or is left out
 * when the copy has no such package; anything else points at the installed one.
 */
function mirrorEntry(installed, at, copy) {
  const stat = fs.lstatSync(installed);
  if (stat.isSymbolicLink()) {
    const real = fs.realpathSync(installed);
    if (inside(real, ROOT) && !inside(real, path.join(FRONTEND, 'node_modules'))) {
      const mapped = path.join(copy, path.relative(ROOT, real));
      if (fs.existsSync(mapped)) link(mapped, at);
      return;
    }
    link(real, at);
    return;
  }
  if (stat.isDirectory()) link(installed, at);
  else fs.copyFileSync(installed, at);
}

function mirrorNodeModules(copy) {
  const installed = path.join(FRONTEND, 'node_modules');
  const mirror = path.join(copy, 'studio-frontend', 'node_modules');
  fs.mkdirSync(mirror);
  for (const entry of fs.readdirSync(installed)) {
    const from = path.join(installed, entry);
    const to = path.join(mirror, entry);
    // A scope holds workspace packages beside installed ones: mirrored one by one.
    if (entry.startsWith('@') && !fs.lstatSync(from).isSymbolicLink()) {
      fs.mkdirSync(to);
      for (const scoped of fs.readdirSync(from)) mirrorEntry(path.join(from, scoped), path.join(to, scoped), copy);
    } else {
      mirrorEntry(from, to, copy);
    }
  }
  // As the frontend's postinstall links it: a kit package resolves through it.
  link(mirror, path.join(copy, 'kits', 'node_modules'));
}

/** Remove the copy: its links first, so nothing they point at is touched. */
function removeCopy(copy) {
  for (const at of links.reverse()) {
    try {
      fs.unlinkSync(at);
    } catch {
      try {
        fs.rmdirSync(at);
      } catch {
        // already gone
      }
    }
  }
  fs.rmSync(copy, { recursive: true, force: true });
}

/** A command line of this script's own words (no input in it), through the shell, where `npm` is a script on Windows. */
function run(cwd, line) {
  console.log(`\n$ ${line}   (in ${cwd})`);
  return spawnSync(line, { cwd, stdio: 'inherit', shell: true }).status === 0;
}

function main() {
  if (!fs.existsSync(path.join(FRONTEND, 'node_modules'))) {
    fail('setup', 'studio-frontend/node_modules is missing: run `npm ci` in studio-frontend/ first');
    return;
  }
  const kitMfes = listMfePackages(FRONTEND).filter((p) => p.kit !== null);
  const asked = process.env.CORE_FRONTEND_PROOF_DIR;
  if (asked) fs.mkdirSync(path.resolve(asked), { recursive: false });
  // The long spelling: Windows' temporary folder may come as a short (8.3) name, which Vite's HTML proxy misreads.
  const copy = fs.realpathSync.native(asked ? path.resolve(asked) : fs.mkdtempSync(path.join(os.tmpdir(), 'core-frontend-proof-')));
  try {
    const files = filesToCopy();
    for (const file of files) {
      const to = path.join(copy, file);
      fs.mkdirSync(path.dirname(to), { recursive: true });
      fs.copyFileSync(path.join(ROOT, file), to);
    }
    mirrorNodeModules(copy);
    const left = listMfePackages(path.join(copy, 'studio-frontend'));
    const kitLeft = left.filter((p) => p.kit !== null);
    console.log(
      `Copied ${files.length} files to ${copy}: ${left.length} MFE package(s) left, ` +
        `${kitMfes.length} kit MFE package(s) and the kits' shell modules left out (${KIT_LIBRARY_FOLDERS.filter((f) => f !== 'shell').join(', ')} kept).`,
    );
    if (kitLeft.length > 0) fail('copy', `kit MFE packages still in the copy: ${kitLeft.map((p) => p.name).join(', ')}`);

    // 1. The build.
    if (!run(path.join(copy, 'studio-frontend'), 'npm run build')) {
      fail('build', '`npm run build` failed without the kits\' MFEs (its output is above)');
      return;
    }

    // 2. The manifests name no kit's MFE.
    const manifests = path.join(copy, 'studio-frontend', 'public', 'generated-mfe-manifests.json');
    if (!fs.existsSync(manifests)) {
      fail('manifests', 'public/generated-mfe-manifests.json was not written');
    } else {
      const text = fs.readFileSync(manifests, 'utf8');
      const named = kitMfes.filter((p) => text.includes(`/${p.name}/`));
      if (named.length > 0) fail('manifests', `name kit MFE packages: ${named.map((p) => p.name).join(', ')}`);
    }
  } finally {
    if (KEEP) console.log(`\nThe copy is kept at ${copy}`);
    else removeCopy(copy);
  }
}

try {
  main();
} catch (e) {
  fail('proof', e instanceof Error ? e.message : String(e));
}
finish();
