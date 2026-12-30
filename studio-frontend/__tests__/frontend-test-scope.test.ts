// scripts/lib/frontend-scope.mjs: the projects of the one Vitest run, and
// which of them a branch's change needs (CI's test-frontend).
import { execFileSync } from 'node:child_process';
import { copyFileSync, existsSync, globSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { afterEach, describe, expect, it } from 'vitest';
import {
  ALWAYS_PROJECTS,
  BUILD_OUTPUT_TESTS,
  listFrontendPackages,
  listVitestProjects,
  scopeOutputs,
  selectScope,
  type FrontendPackage,
} from '../scripts/lib/frontend-scope.mjs';

const ROOT = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const REPO = path.resolve(ROOT, '..');

// A small workspace: mfe-shared and the SDK under every package, a kit's
// shared library under two MFEs of two kits, a kit with a shell module, and
// a dependant two levels down (a-mfe -> b-shared -> git-shared), listed
// before its dependency, so one pass over direct dependants misses it.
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
  pkg('kits/alpha/mfe', '@cs/a-mfe', ['@cs/b-shared']),
  pkg('kits/beta/shared', '@cs/b-shared', ['@cs/git-shared']),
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
    expect(s.projects).toEqual([
      'root',
      'shell',
      '@cs/a-mfe',
      '@cs/activity-mfe',
      '@cs/admin-mfe',
      '@cs/b-shared',
      '@cs/git-shared',
      '@cs/releases-mfe',
    ]);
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

describe('scopeOutputs (the step outputs CI reads)', () => {
  it('runs every project but the build readers and type-checks all, for a full scope', () => {
    expect(scopeOutputs(scope('studio-frontend/package.json'))).toEqual({
      full: 'true',
      vitest_args: '--project=!shell-build-output',
      type_check_only: '',
      type_check_skip: 'false',
    });
  });

  it('names each selected project and package, for a selected scope', () => {
    expect(scopeOutputs(scope('kits/beta/shared/src/a.ts'))).toEqual({
      full: 'false',
      vitest_args: '--project root --project shell --project @cs/a-mfe --project @cs/b-shared',
      type_check_only: '@cs/a-mfe,@cs/b-shared',
      type_check_skip: 'false',
    });
  });

  it('skips the type-check when a selected scope has no package', () => {
    expect(scopeOutputs(scope('studio-frontend/src-app/app/layout/Shell.tsx'))).toEqual({
      full: 'false',
      vitest_args: '--project root --project shell',
      type_check_only: '',
      type_check_skip: 'true',
    });
  });
});

describe('frontend-test-scope.mjs on a git history', () => {
  const made: string[] = [];
  afterEach(() => {
    for (const dir of made.splice(0)) rmSync(dir, { recursive: true, force: true });
  });

  /** A throwaway repository with one kit MFE, a branch adding `file` to it, and the script's output for `args`. */
  function scopeOfBranchAdding(file: string, args = ['--base', 'base']): string {
    const repoDir = mkdtempSync(path.join(os.tmpdir(), 'frontend-scope-'));
    // An empty global config of its own (git refuses Windows' null device for it).
    const configDir = mkdtempSync(path.join(os.tmpdir(), 'frontend-scope-config-'));
    made.push(repoDir, configDir);
    const globalConfig = path.join(configDir, 'gitconfig');
    writeFileSync(globalConfig, '');
    const env: NodeJS.ProcessEnv = { ...process.env, GIT_CONFIG_GLOBAL: globalConfig, GIT_CONFIG_NOSYSTEM: '1' };
    delete env.GITHUB_OUTPUT;
    delete env.GITHUB_STEP_SUMMARY;
    // A caller's repository-selecting variables (a git hook exports GIT_DIR)
    // would point these commands at that repository instead of the temp one.
    for (const key of ['GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE', 'GIT_COMMON_DIR']) delete env[key];
    const git = (...a: string[]) =>
      execFileSync('git', ['-c', 'user.name=t', '-c', 'user.email=t@t', '-c', 'commit.gpgsign=false', ...a], { cwd: repoDir, env, encoding: 'utf8' });
    const write = (rel: string, text: string) => {
      mkdirSync(path.dirname(path.join(repoDir, rel)), { recursive: true });
      writeFileSync(path.join(repoDir, rel), text);
    };
    for (const script of ['frontend-test-scope.mjs', 'lib/frontend-scope.mjs', 'lib/kits-layout.mjs']) {
      const target = path.join(repoDir, 'studio-frontend', 'scripts', script);
      mkdirSync(path.dirname(target), { recursive: true });
      copyFileSync(path.join(ROOT, 'scripts', script), target);
    }
    write('kits/demo/mfe/package.json', JSON.stringify({ name: '@demo/mfe', scripts: { 'type-check': 'tsc' } }));
    write('kits/demo/mfe/vitest.config.ts', 'export default {};\n');
    git('init', '-q');
    git('add', '.');
    git('commit', '-qm', 'base');
    git('branch', 'base');
    write(file, 'export {};\n');
    git('add', '.');
    git('commit', '-qm', 'change');
    return execFileSync(process.execPath, ['studio-frontend/scripts/frontend-test-scope.mjs', ...args], {
      cwd: repoDir,
      env,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
    });
  }

  it('selects the package of a changed file', () => {
    expect(scopeOfBranchAdding('kits/demo/mfe/src/e.ts')).toContain('Changed packages: @demo/mfe');
  });

  it('selects the package of a changed file with a non-ASCII name', () => {
    expect(scopeOfBranchAdding('kits/demo/mfe/src/é.ts')).toContain('Changed packages: @demo/mfe');
  });

  it('runs everything when the changed files cannot be listed', () => {
    expect(scopeOfBranchAdding('kits/demo/mfe/src/e.ts', ['--base', 'no-such-ref'])).toContain('Scope: everything');
  });

  it('runs everything for --all', () => {
    expect(scopeOfBranchAdding('kits/demo/mfe/src/e.ts', ['--all'])).toContain('Scope: everything');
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

  // One run's --passWithNoTests=false fails only when no project finds a
  // file, so a project whose tests all moved out of its include, or were
  // deleted, would pass unseen.
  it('each find at least one test file under their own include', async () => {
    for (const project of projects) {
      const mod = (await import(pathToFileURL(project.config).href)) as { default: unknown };
      const loaded = typeof mod.default === 'function' ? await mod.default({ command: 'serve', mode: 'test' }) : mod.default;
      const config = loaded as { root?: string; test?: { include?: string[]; exclude?: string[] } };
      const root = config.root ?? path.dirname(project.config);
      const include = config.test?.include ?? ['**/*.{test,spec}.?(c|m)[jt]s?(x)'];
      const exclude = [...(config.test?.exclude ?? []), ...(project.name === 'shell' ? BUILD_OUTPUT_TESTS : [])];
      const files = globSync(include, {
        cwd: root,
        exclude: (name: string) => /(^|[\\/])(node_modules|dist)$/.test(name),
      }).filter((file) => !exclude.some((glob) => path.posix.matchesGlob(file.split(path.sep).join('/'), glob)));
      expect(files.length, `${project.name}: no file matches ${include.join(', ')} in ${root}`).toBeGreaterThan(0);
    }
  }, 120_000);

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
