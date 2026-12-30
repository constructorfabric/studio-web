// scripts/lib/mfe-tools.ts (buildMfes, buildJobs) and
// scripts/run-mfe-type-checks.mjs's --only (scripts/lib/type-check-select.mjs):
// what decides whether CI's Build and Type-check steps fail.
import { execFileSync } from 'node:child_process';
import { EventEmitter } from 'node:events';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

// Each spawned build: whether it fails, and whether the last chunk of its
// output arrives after `exit` (Node allows it: the pipes may still be open).
const h = vi.hoisted(() => ({
  failing: new Set<string>(),
  tailAfterExit: false,
  spawned: [] as string[],
}));

vi.mock('child_process', async (importOriginal) => ({
  ...(await importOriginal<object>()),
  spawn: (_cmd: string, _args: string[], options: { cwd: string }) => {
    const proc = Object.assign(new EventEmitter(), { stdout: new EventEmitter(), stderr: new EventEmitter() });
    const name = path.basename(options.cwd);
    h.spawned.push(name);
    const code = h.failing.has(name) ? 1 : 0;
    const tailAfterExit = h.tailAfterExit;
    setTimeout(() => {
      proc.stderr.emit('data', Buffer.from(`building ${name}...\n`));
      const tail = () => proc.stderr.emit('data', Buffer.from(`END-OF-${name}\n`));
      if (!tailAfterExit) tail();
      proc.emit('exit', code);
      if (tailAfterExit) tail();
      proc.emit('close', code);
    }, 0);
    return proc;
  },
}));
vi.mock('fs', async (importOriginal) => ({ ...(await importOriginal<object>()), existsSync: () => true }));
vi.mock('../scripts/lib/expose-css.js', () => ({ completeExposeCssIn: () => {} }));

const { buildJobs, buildMfes } = await import('../scripts/lib/mfe-tools');
const { selectOnly } = await import('../scripts/lib/type-check-select.mjs');

const ROOT = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const mfes = (...names: string[]) =>
  names.map((name, i) => ({ name, port: 3000 + i, dir: path.join(path.sep, 'nowhere', name) }));

/** What buildMfes prints and whether it rejects, with its message. */
async function build(list: ReturnType<typeof mfes>, jobs: number): Promise<{ printed: string; error: string | null }> {
  let printed = '';
  vi.spyOn(console, 'log').mockImplementation(() => {});
  vi.spyOn(process.stdout, 'write').mockImplementation((chunk) => {
    printed += String(chunk);
    return true;
  });
  let error: string | null = null;
  try {
    await buildMfes(list, { jobs });
  } catch (e) {
    error = e instanceof Error ? e.message : String(e);
  }
  vi.restoreAllMocks();
  return { printed, error };
}

describe('buildMfes', () => {
  beforeEach(() => {
    h.failing.clear();
    h.tailAfterExit = false;
    h.spawned.length = 0;
  });
  afterEach(() => vi.restoreAllMocks());

  it('prints the end of a failed build output that arrives between exit and close', async () => {
    h.failing.add('a-mfe');
    h.tailAfterExit = true;
    const { printed, error } = await build(mfes('a-mfe', 'b-mfe'), 2);
    expect(printed).toContain('END-OF-a-mfe');
    expect(printed).toContain('END-OF-b-mfe');
    expect(error).toContain('a-mfe');
  });

  it('runs every build after one fails, with jobs > 1, and rejects naming the failures', async () => {
    h.failing.add('a-mfe');
    h.failing.add('c-mfe');
    const { error } = await build(mfes('a-mfe', 'b-mfe', 'c-mfe', 'd-mfe'), 2);
    expect([...h.spawned].sort()).toEqual(['a-mfe', 'b-mfe', 'c-mfe', 'd-mfe']);
    expect(error).toBe('MFE build failed for 2 package(s): a-mfe, c-mfe');
  });

  it('stops at the first failed build one at a time', async () => {
    h.failing.add('a-mfe');
    const { error } = await build(mfes('a-mfe', 'b-mfe'), 1);
    expect(h.spawned).toEqual(['a-mfe']);
    expect(error).toContain('a-mfe');
  });

  it('resolves when every build passes', async () => {
    const { error } = await build(mfes('a-mfe', 'b-mfe', 'c-mfe'), 3);
    expect(error).toBeNull();
    expect([...h.spawned].sort()).toEqual(['a-mfe', 'b-mfe', 'c-mfe']);
  });
});

describe('buildJobs', () => {
  it('reads --jobs first, then MFE_BUILD_JOBS, else 1', () => {
    expect(buildJobs(['--jobs=4'], { MFE_BUILD_JOBS: '2' })).toBe(4);
    expect(buildJobs([], { MFE_BUILD_JOBS: '2' })).toBe(2);
    expect(buildJobs([], {})).toBe(1);
    expect(buildJobs([], { MFE_BUILD_JOBS: '' })).toBe(1);
  });

  it('refuses anything but a positive integer', () => {
    for (const raw of ['0', '-1', '1.5', 'three', ' ']) {
      expect(() => buildJobs([`--jobs=${raw}`], {}), raw).toThrow(/Invalid MFE build jobs/);
      expect(() => buildJobs([], { MFE_BUILD_JOBS: raw }), raw).toThrow(/Invalid MFE build jobs/);
    }
  });
});

describe('run-mfe-type-checks --only', () => {
  const projects = [
    { name: 'admin-mfe', packageName: '@constructor-studio/admin-mfe', cwd: '/a' },
    { name: 'releases-mfe', packageName: '@constructor-studio/releases-mfe', cwd: '/r' },
  ];

  it('selects a package by its package.json name or its folder name', () => {
    expect(selectOnly(projects, ['@constructor-studio/releases-mfe'])).toEqual([projects[1]]);
    expect(selectOnly(projects, ['admin-mfe', '@constructor-studio/releases-mfe'])).toEqual(projects);
    expect(selectOnly(projects, [])).toEqual([]);
  });

  it('refuses a name that is no package', () => {
    expect(() => selectOnly(projects, ['admin-mfe', 'no-such-mfe'])).toThrow('--only names no package with a type-check: no-such-mfe.');
  });

  it('fails the run for an unknown name before type-checking anything', () => {
    const run = () =>
      execFileSync(process.execPath, [path.join(ROOT, 'scripts', 'run-mfe-type-checks.mjs'), '--only=no-such-mfe'], {
        cwd: ROOT,
        encoding: 'utf8',
        stdio: 'pipe',
      });
    expect(run).toThrow(/--only names no package with a type-check: no-such-mfe/);
  });
});
