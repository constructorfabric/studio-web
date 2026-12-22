// The shell SDK's shared-dependency contract, held at build (#1155):
// `studio-frontend/src-app/mfe_packages/shell-sdk/contract.js` lists the
// modules the shell provides a kit's bundle (Module Federation singletons)
// and the versions it admits of each. The shell refuses a bundle built
// outside a range at load time (`kitShared.ts`); this check keeps the tree
// itself inside the contract, so the refusal never meets a bundle built here.
//
// - the shell is built with a version of each singleton inside its range;
// - every MFE package (the portal's, the kits', the examples) that names a
//   singleton names a version inside its range;
// - every Module Federation build leaves exactly the singletons external:
//   through the SDK (`sharedExternals()`), or a literal list equal to it;
// - a kit's MFE reaches nothing in the portal's folder: no relative path out
//   of its package at any depth, no import of a `studio-frontend/` path, no
//   `@frontx-test-utils` alias. It takes what it needs from the SDK's
//   packages.
//
//   node --test scripts/shared-contract.test.mjs
//
// Node only: it reads package.json files, the lock and the configs, so it
// runs before `npm ci`.

import assert from 'node:assert/strict';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, join, relative, resolve, sep } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const frontend = join(root, 'studio-frontend');
const sdkDir = join(frontend, 'src-app', 'mfe_packages', 'shell-sdk');
const { SHARED_SINGLETONS, SHARED_MODULES, satisfies, parseRange } = await import(
  pathToFileURL(join(sdkDir, 'contract.js')).href
);
const { listMfePackages } = await import(pathToFileURL(join(frontend, 'scripts', 'lib', 'kits-layout.mjs')).href);

const readJson = (path) => JSON.parse(readFileSync(path, 'utf8'));
const rel = (path) => relative(root, path).split('\\').join('/');

/** Every MFE package: the portal's and the kits' workspaces, and the examples a kit copies. */
function mfePackages() {
  const out = listMfePackages(frontend).map((p) => p.dir);
  for (const example of ['hello-kit', 'kit-template/mfe']) {
    const dir = join(frontend, 'examples', 'kits', example);
    if (existsSync(join(dir, 'package.json'))) out.push(dir);
  }
  return out;
}

/** The version a package.json spec pins: exact, or the base of `^`/`~`; null for anything else. */
function pinned(spec) {
  const aliased = /^npm:(?:@[^/]+\/)?[^@]+@(.+)$/.exec(spec);
  const found = /^[\^~=v]*(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)$/.exec((aliased ? aliased[1] : spec).trim());
  return found ? found[1] : null;
}

test('every singleton has a range that reads', () => {
  assert.ok(SHARED_MODULES.length > 0);
  for (const [module, range] of Object.entries(SHARED_SINGLETONS)) {
    assert.ok(parseRange(range), `${module}: ${range} does not read`);
  }
});

test("the shell is built with a version of each singleton inside the contract's range", () => {
  const lock = readJson(join(frontend, 'package-lock.json'));
  for (const module of SHARED_MODULES) {
    const version = lock.packages?.[`node_modules/${module}`]?.version;
    assert.ok(version, `${module} is not in studio-frontend/package-lock.json`);
    assert.ok(
      satisfies(version, SHARED_SINGLETONS[module]),
      `the shell is built with ${module} ${version}, outside the contract's ${SHARED_SINGLETONS[module]}: ` +
        'move the range to the new line in shell-sdk/contract.js (a new major of the shell SDK, or a new minor while 0.x) or pin the old version',
    );
  }
});

test("every MFE package that names a singleton names a version inside the contract's range", () => {
  const problems = [];
  for (const dir of mfePackages()) {
    const manifest = readJson(join(dir, 'package.json'));
    for (const section of ['dependencies', 'devDependencies', 'peerDependencies']) {
      for (const [module, spec] of Object.entries(manifest[section] ?? {})) {
        const range = SHARED_SINGLETONS[module];
        if (range === undefined) continue;
        // A library's peer may state the contract's range itself (the shell SDK does).
        if (section === 'peerDependencies' && spec.trim() === range) continue;
        const version = pinned(spec);
        if (version === null || !satisfies(version, range)) {
          problems.push(`${rel(dir)}/package.json: ${section}.${module} ${spec} (the contract takes ${range})`);
        }
      }
    }
  }
  assert.deepEqual(problems, []);
});

/** The modules a Vite config leaves external, or why it cannot be read. */
function externalsOf(source) {
  if (/from '@constructor-studio\/shell-sdk\/vite'/.test(source) && /sharedExternals\(\)/.test(source)) {
    return { modules: [...SHARED_MODULES], via: 'sdk' };
  }
  const literal = /const sharedDeps = \[([^\]]*)\]/.exec(source);
  if (!literal) return null;
  return { modules: [...literal[1].matchAll(/'([^']+)'/g)].map((m) => m[1]), via: 'literal' };
}

test('every Module Federation build leaves exactly the singletons external', () => {
  const problems = [];
  let seen = 0;
  for (const dir of mfePackages()) {
    const config = join(dir, 'vite.config.ts');
    if (!existsSync(config)) continue;
    const source = readFileSync(config, 'utf8');
    if (!/federation\(/.test(source)) continue; // a frame package (ADR-0021): no remote, nothing shared
    seen += 1;
    const externals = externalsOf(source);
    if (!externals) {
      problems.push(`${rel(config)}: no shared externals (use sharedExternals() from @constructor-studio/shell-sdk/vite)`);
      continue;
    }
    const missing = SHARED_MODULES.filter((m) => !externals.modules.includes(m));
    const extra = externals.modules.filter((m) => !SHARED_MODULES.includes(m));
    if (missing.length || extra.length) {
      problems.push(`${rel(config)}: missing [${missing.join(', ')}], not in the contract [${extra.join(', ')}]`);
    }
  }
  assert.ok(seen > 0, 'no Module Federation build found');
  assert.deepEqual(problems, []);
});

/** A kit's MFE files we write: sources and configs, not builds or installs. */
function kitFiles(dir) {
  const out = [];
  for (const entry of readdirSync(dir)) {
    if (['node_modules', 'dist', '.__mf__temp'].includes(entry)) continue;
    const path = join(dir, entry);
    if (statSync(path).isDirectory()) out.push(...kitFiles(path));
    else if (/\.(ts|tsx|mts|js|mjs|json)$/.test(entry)) out.push(path);
  }
  return out;
}

/**
 * The quoted relative paths in a kit MFE's `file` that climb out of its
 * package `dir`, however deep the file sits: an import, a config's `paths`
 * or `extends`, a path a build config resolves.
 */
function pathsOutOf(dir, file, source) {
  const out = [];
  for (const [, path] of source.matchAll(/['"](\.{1,2}\/[^'"\s]*)/g)) {
    const target = resolve(dirname(file), path);
    if (target !== dir && !target.startsWith(dir + sep)) out.push(path);
  }
  return out;
}

/** What a source imports, re-exports, imports dynamically or requires, by specifier. */
const specifiersOf = (source) =>
  [...source.matchAll(/\b(?:from|import|require)\s*\(?\s*['"]([^'"]+)['"]/g)].map((m) => m[1]);

test("a kit's MFE reaches nothing in the portal's folder, only the SDK's packages", () => {
  const problems = [];
  const kits = listMfePackages(frontend).filter((p) => p.kit !== null);
  assert.ok(kits.length > 0, 'no kit MFE found');
  for (const { dir } of kits) {
    for (const file of kitFiles(dir)) {
      const source = readFileSync(file, 'utf8');
      // A path into studio-frontend is a specifier that names it: a model of
      // a repository's layout may say `studio-frontend/` in its test data.
      if (specifiersOf(source).some((s) => /(^|\/)studio-frontend\//.test(s))) {
        problems.push(`${rel(file)}: a path into studio-frontend`);
      }
      for (const path of pathsOutOf(dir, file, source)) {
        problems.push(`${rel(file)}: a relative path out of the kit's package, ${path}`);
      }
      if (/@frontx-test-utils\//.test(source)) {
        problems.push(`${rel(file)}: the portal's test utilities (use @constructor-studio/shell-sdk/testing)`);
      }
    }
    const manifest = readJson(join(dir, 'package.json'));
    if (!manifest.devDependencies?.['@constructor-studio/shell-sdk'] && !manifest.dependencies?.['@constructor-studio/shell-sdk']) {
      problems.push(`${rel(dir)}/package.json: does not name @constructor-studio/shell-sdk`);
    }
  }
  assert.deepEqual(problems, []);
});

test("the SDK package publishes every file its exports name", () => {
  const manifest = readJson(join(sdkDir, 'package.json'));
  for (const [subpath, target] of Object.entries(manifest.exports)) {
    for (const file of Object.values(target)) {
      assert.ok(existsSync(join(sdkDir, file)), `${subpath}: ${file} does not exist`);
      assert.ok(/^\.\/[^/]+\.(js|d\.ts)$/.test(file), `${subpath}: ${file} is not a top-level .js/.d.ts the files list carries`);
    }
  }
});
