// scripts/lib/kits-layout.mjs says once which folders of a kit are its
// packages. eslint.config.js and kits/eslint.config.js build their patterns
// from it; the spellings a tool takes only as a literal are held to it here:
// package.json's `workspaces`, which npm installs, and
// .dependency-cruiser.cjs's `doNotFollow`. A folder npm installs but the
// listing skips would be built, checked and shown by nothing, and fail no
// test (every build script, the manifest, the type checks and the overlay
// contract read `listMfePackages`).
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterAll, describe, expect, it } from 'vitest';
import {
  KIT_LIBRARY_DIR,
  KIT_LIBRARY_FOLDERS,
  KIT_MFE_DIR,
  KIT_MFE_FOLDERS,
  listKitLibraries,
  listMfePackages,
} from '../scripts/lib/kits-layout.mjs';

const ROOT = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const KITS = path.resolve(ROOT, '..', 'kits');

const { workspaces } = JSON.parse(readFileSync(path.join(ROOT, 'package.json'), 'utf8')) as { workspaces: string[] };
const kitWorkspaces = workspaces.filter((glob) => glob.startsWith('../kits/'));

/** Whether npm installs `kits/<slug>/<folder>` as a workspace, by package.json's globs. */
const npmTakes = (folder: string): boolean =>
  kitWorkspaces.some((glob) => path.posix.matchesGlob(`../kits/some-kit/${folder}`, glob));

const depcruise = createRequire(import.meta.url)('../.dependency-cruiser.cjs') as {
  options: { doNotFollow: { path: string[] } };
};
/** The doNotFollow entry for a kit's MFE builds. */
const kitDist = depcruise.options.doNotFollow.path.filter((p) => p.includes('kits/'));

/** Folder names at the edges of the patterns. */
const EDGE_NAMES = [
  'mfe',
  'mfe-releases',
  'mfe-x',
  'mfe-',
  'mfe-Foo',
  'mfe-foo_bar',
  'mfe-a.b',
  'mfes',
  'mfe2',
  'mfe_x',
  'Mfe',
  'xmfe',
  'shell',
  'shared',
  'shells',
  'backend',
  'types',
];

/** Every folder name inside a kit's folder on the real tree. */
function treeNames(): string[] {
  const names = new Set<string>();
  for (const kit of readdirSync(KITS, { withFileTypes: true })) {
    if (!kit.isDirectory() || kit.name.startsWith('.') || kit.name === 'node_modules') continue;
    for (const part of readdirSync(path.join(KITS, kit.name), { withFileTypes: true })) {
      if (part.isDirectory()) names.add(part.name);
    }
  }
  return [...names].sort();
}

const names = [...EDGE_NAMES, ...treeNames()];

describe("a kit's package folders", () => {
  it('are what package.json names as workspaces', () => {
    expect(kitWorkspaces).toEqual([...KIT_MFE_FOLDERS, ...KIT_LIBRARY_FOLDERS].map((folder) => `../kits/*/${folder}`));
  });

  it('are listed exactly where npm installs one, on the tree and at the edges', () => {
    expect(treeNames()).toEqual(expect.arrayContaining(['mfe', 'mfe-releases', 'shell', 'shared']));
    expect(names.filter((name) => npmTakes(name) !== (KIT_MFE_DIR.test(name) || KIT_LIBRARY_DIR.test(name)))).toEqual(
      []
    );
    expect(names.filter((name) => KIT_MFE_DIR.test(name) && KIT_LIBRARY_DIR.test(name))).toEqual([]);
  });

  it("are the MFE builds dependency-cruiser does not follow, and no other folder's", () => {
    expect(kitDist).toHaveLength(1);
    const skips = (name: string) => new RegExp(kitDist[0]).test(`../kits/some-kit/${name}/dist/index.js`);
    expect(names.filter((name) => skips(name) !== KIT_MFE_DIR.test(name))).toEqual([]);
  });
});

describe('listMfePackages and listKitLibraries', () => {
  const tmp = mkdtempSync(path.join(tmpdir(), 'kits-layout-'));
  const frontend = path.join(tmp, 'studio-frontend');
  const pkg = (dir: string, name?: string) => {
    mkdirSync(dir, { recursive: true });
    writeFileSync(path.join(dir, 'package.json'), JSON.stringify(name ? { name } : {}));
  };
  const kit = (...parts: string[]) => path.join(tmp, 'kits', ...parts);
  afterAll(() => rmSync(tmp, { recursive: true, force: true }));

  pkg(path.join(frontend, 'src-app', 'mfe_packages', 'core-mfe'), '@constructor-studio/core-mfe');
  mkdirSync(path.join(frontend, 'src-app', 'mfe_packages', 'no-package'), { recursive: true });
  pkg(kit('alpha', 'mfe'), '@constructor-studio/alpha-mfe');
  pkg(kit('alpha', 'mfe-extra'), '@constructor-studio/extra-mfe');
  // npm installs it (`mfe-*`), so it is listed rather than skipped unseen.
  pkg(kit('alpha', 'mfe-Odd_name'), '@constructor-studio/odd-mfe');
  pkg(kit('alpha', 'mfes'), '@constructor-studio/not-a-workspace');
  pkg(kit('alpha', 'shell'), '@constructor-studio/alpha-shell');
  pkg(kit('alpha', 'shared'), '@constructor-studio/alpha-shared');
  mkdirSync(kit('alpha', 'mfe-empty'), { recursive: true });
  writeFileSync(kit('alpha', 'mfe-file'), '');
  pkg(kit('.hidden', 'mfe'), '@constructor-studio/hidden-mfe');
  pkg(kit('node_modules', 'mfe'), '@constructor-studio/installed-mfe');

  const listed = (packages: { name: string; dir: string; kit: string | null }[]) =>
    packages.map(({ name, dir, kit }) => [name, path.relative(tmp, dir).split(path.sep).join('/'), kit]);

  it("lists the core's MFEs and every MFE folder of a kit, with its kit, by name", () => {
    expect(listed(listMfePackages(frontend))).toEqual([
      ['alpha-mfe', 'kits/alpha/mfe', 'alpha'],
      ['core-mfe', 'studio-frontend/src-app/mfe_packages/core-mfe', null],
      ['extra-mfe', 'kits/alpha/mfe-extra', 'alpha'],
      ['odd-mfe', 'kits/alpha/mfe-Odd_name', 'alpha'],
    ]);
  });

  it("lists a kit's library packages apart from its MFEs", () => {
    expect(listed(listKitLibraries(frontend))).toEqual([
      ['alpha-shared', 'kits/alpha/shared', 'alpha'],
      ['alpha-shell', 'kits/alpha/shell', 'alpha'],
    ]);
  });

  it('refuses two packages of one name, across kits', () => {
    pkg(kit('beta', 'mfe-extra'), '@constructor-studio/extra-mfe');
    try {
      expect(() => listMfePackages(frontend)).toThrow('two MFE packages are named extra-mfe');
    } finally {
      rmSync(kit('beta'), { recursive: true, force: true });
    }
  });

  it('refuses a package without a name', () => {
    pkg(kit('beta', 'mfe'));
    try {
      expect(() => listMfePackages(frontend)).toThrow('no "name"');
    } finally {
      rmSync(kit('beta'), { recursive: true, force: true });
    }
  });
});
