// scripts/lib/frontend-scope.mjs: the projects of the one Vitest run, and
// which of them a branch's change needs (CI's test-frontend).
import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import {
  ALWAYS_PROJECTS,
  BUILD_OUTPUT_TESTS,
  listFrontendPackages,
  listVitestProjects,
  selectScope,
  type FrontendPackage,
} from '../scripts/lib/frontend-scope.mjs';

const ROOT = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const REPO = path.resolve(ROOT, '..');

// A small workspace: mfe-shared and the SDK under every package, a kit's
// shared library under two MFEs of two kits, a kit with a shell module.
const repo = path.join(path.sep, 'repo');
function pkg(dir: string, packageName: string, deps: string[], extra: Partial<FrontendPackage> = {}): FrontendPackage {
  const kit = /^kits\/([^/]+)\//.exec(dir)?.[1] ?? null;
  return {
    name: packageName.split('/').pop() as string,
    packageName,
    dir: path.join(repo, ...dir.split('/')),
    kit,
    vitestConfig: path.join(repo, ...dir.split('/'), 'vitest.config.ts'),
    typeCheck: true,
    deps,
    ...extra,
  };
}
const BASE = ['@cs/mfe-shared', '@cs/shell-sdk'];
const PACKAGES: FrontendPackage[] = [
  pkg('studio-frontend/src-app/mfe_packages/shared', '@cs/mfe-shared', []),
  pkg('studio-frontend/src-app/mfe_packages/shell-sdk', '@cs/shell-sdk', [], { typeCheck: false }),
  pkg('studio-frontend/src-app/mfe_packages/admin-mfe', '@cs/admin-mfe', [...BASE, '@cs/git-shared']),
  pkg('kits/git/shared', '@cs/git-shared', BASE),
  pkg('kits/git/mfe', '@cs/activity-mfe', [...BASE, '@cs/git-shared']),
  pkg('kits/git/shell', '@cs/git-shell', [...BASE, '@cs/git-shared'], { vitestConfig: null }),
  pkg('kits/delivery/mfe-releases', '@cs/releases-mfe', [...BASE, '@cs/git-shared']),
  pkg('kits/ide/shell', '@constructor-studio/ide-shell', BASE),
  pkg('kits/spec/mfe', '@cs/spec-mfe', BASE),
];

const scope = (...files: string[]) => selectScope(files, PACKAGES, repo);

describe('selectScope', () => {
  it('runs a changed MFE alone with root and shell', () => {
    const s = scope('kits/spec/mfe/src/Graph.tsx');
    expect(s.full).toBe(false);
    expect(s.changed).toEqual(['@cs/spec-mfe']);
    expect(s.projects).toEqual(['root', 'shell', '@cs/spec-mfe']);
    expect(s.typeCheck).toEqual(['@cs/spec-mfe']);
  });

  it('adds every package depending on a changed library, transitively', () => {
    const s = scope('kits/git/shared/src/model.ts');
    expect(s.projects).toEqual(['root', 'shell', '@cs/activity-mfe', '@cs/admin-mfe', '@cs/git-shared', '@cs/releases-mfe']);
    // The shell module has no Vitest config, but is type-checked.
    expect(s.typeCheck).toContain('@cs/git-shell');
  });

  it('runs everything for what every package builds on', () => {
    for (const file of [
      'studio-frontend/src-app/mfe_packages/shared/src/index.ts',
      'studio-frontend/src-app/mfe_packages/shell-sdk/vitest.js',
      'studio-frontend/package.json',
      'studio-frontend/package-lock.json',
      'studio-frontend/vitest.shared.ts',
      'studio-frontend/vitest.setup.ts',
      'studio-frontend/vitest.config.ts',
      'studio-frontend/eslint.config.js',
      'studio-frontend/tsconfig.json',
      'studio-frontend/src-app/vitest.mfe.base.ts',
      'studio-frontend/src-app/__test-utils__/render.tsx',
      'studio-frontend/src/api/sse/FetchEventSource.ts',
      'studio-frontend/scripts/lib/frontend-scope.mjs',
      'studio-frontend/__tests__/kits-layout.test.ts',
      'kits/eslint.config.js',
      'deploy/k8s/studio-environments/dev.yaml',
      '.github/workflows/studio-delivery.yml',
    ]) {
      const s = scope('kits/spec/mfe/src/a.ts', file);
      expect(s.full, file).toBe(true);
      expect(s.projects.length, file).toBe(2 + PACKAGES.filter((p) => p.vitestConfig).length);
      expect(s.typeCheck, file).not.toContain('@cs/shell-sdk');
    }
  });

  it('runs everything when a package folder has no package (removed or renamed)', () => {
    expect(scope('kits/gone/mfe/src/a.ts').full).toBe(true);
    expect(scope('studio-frontend/src-app/mfe_packages/old-mfe/package.json').full).toBe(true);
  });

  it("selects only root and shell for the shell app, docs and a kit's Rust crates", () => {
    for (const file of [
      'studio-frontend/src-app/app/layout/Shell.tsx',
      'studio-frontend/public/favicon.svg',
      'studio-frontend/e2e/smoke.spec.ts',
      'studio-frontend/README.md',
      'studio-frontend/Dockerfile',
      'kits/git/backend/src/lib.rs',
      'kits/git/e2e/tests/flow.rs',
      'kits/git/shared/README.md',
      'studio-backend/src/main.rs',
      'docs/adr/0001.md',
    ]) {
      const s = scope(file);
      expect(s.full, file).toBe(false);
      expect(s.projects, file).toEqual([...ALWAYS_PROJECTS]);
      expect(s.typeCheck, file).toEqual([]);
    }
  });

  it("selects a kit's packages for its other files (kit.json, bridge/)", () => {
    expect(scope('kits/git/kit.json').changed).toEqual(['@cs/activity-mfe', '@cs/git-shared', '@cs/git-shell']);
    expect(scope('kits/ide/bridge/protocol.json').changed).toEqual(['@constructor-studio/ide-shell']);
  });

  it("selects ide-shell for the shell's themes, which its token script imports", () => {
    expect(scope('studio-frontend/src-app/app/themes/default.ts').changed).toEqual(['@constructor-studio/ide-shell']);
  });

  it('takes Windows separators and blank lines', () => {
    expect(scope('kits\\spec\\mfe\\src\\a.ts', '', '  ').projects).toEqual(['root', 'shell', '@cs/spec-mfe']);
  });
});

describe('the projects of this repository', () => {
  const packages = listFrontendPackages(ROOT);
  const projects = listVitestProjects(ROOT);

  it('are root, shell and every package with a vitest.config.ts, each once', () => {
    const names = projects.map((p) => p.name);
    expect(names.slice(0, 2)).toEqual(['root', 'shell']);
    expect(new Set(names).size).toBe(names.length);
    expect(names.slice(2)).toEqual(packages.filter((p) => p.vitestConfig).map((p) => p.packageName));
    for (const project of projects) expect(existsSync(project.config), project.config).toBe(true);
  });

  it("leave the build's readers, which exist, to their own project", () => {
    for (const file of BUILD_OUTPUT_TESTS) expect(existsSync(path.join(ROOT, 'src-app', file)), file).toBe(true);
  });

  it('cover every package that has a test script', () => {
    for (const p of packages) {
      const { scripts } = JSON.parse(readFileSync(path.join(p.dir, 'package.json'), 'utf8')) as {
        scripts?: Record<string, string>;
      };
      if (scripts?.['test:unit']?.includes('vitest')) expect(p.vitestConfig, p.packageName).not.toBeNull();
    }
  });

  it("are all selected by a change to mfe-shared, and a kit's own change selects few", () => {
    expect(selectScope(['studio-frontend/src-app/mfe_packages/shared/src/index.ts'], packages, REPO).full).toBe(true);
    const releases = packages.find((p) => p.packageName === '@constructor-studio/releases-mfe');
    expect(releases).toBeDefined();
    const s = selectScope(['kits/delivery/mfe-releases/src/index.ts'], packages, REPO);
    expect(s.full).toBe(false);
    expect(s.projects).toEqual(['root', 'shell', '@constructor-studio/releases-mfe']);
  });
});
