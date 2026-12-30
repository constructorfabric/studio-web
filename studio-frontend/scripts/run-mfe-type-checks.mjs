import { spawn } from 'node:child_process';
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';
import { listKitLibraries, listMfePackages } from './lib/kits-layout.mjs';
import { selectOnly } from './lib/type-check-select.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, '..');
const npmCommand = process.platform === 'win32' ? 'npm.cmd' : 'npm';

// Per-MFE type-check timeout. Type-checking rarely takes more than a couple
// of minutes; 15m is a generous ceiling that still catches a genuinely hung
// child without surprising an intentionally slow run. Overridable via
// `--timeout=<ms>` on the CLI; 0 disables.
const defaultTypeCheckTimeoutMs = 15 * 60 * 1000;

function printUsage() {
  console.log(
    `Usage: node scripts/run-mfe-type-checks.mjs [--parallel] [--jobs=<n>] [--timeout=<ms>] [--only=<pkg,...>]

Options:
  --parallel     Run per-MFE type-check concurrently. Defaults to sequential,
                 which keeps interleaved stdout readable for small runs; use
                 --parallel for CI or multi-MFE repos where fanning out
                 saves wall-clock time.
  --jobs=<n>     Run at most <n> type-checks at once (implies --parallel).
                 Each package's output is printed whole, under its name, as
                 soon as it finishes. Without it --parallel starts them all.
  --timeout=<ms> Per-child timeout in milliseconds. Default ${defaultTypeCheckTimeoutMs}
                 (15 minutes); 0 disables. On timeout the child is sent
                 SIGTERM, then SIGKILL after a 5 s grace period.
  --only=<pkg,...>
                 Type-check only these packages: names as this script
                 prints them, or package.json names, comma-separated. An
                 empty list checks nothing. CI passes the packages a branch
                 changed and their dependants (scripts/frontend-test-scope.mjs).
  -h, --help     Print this message.
`,
  );
}

function parseArgs(argv) {
  let parallel = false;
  let help = false;
  /** @type {number | null} */
  let timeoutMs = null;
  /** @type {number | null} */
  let jobs = null;
  /** @type {string[] | null} */
  let only = null;

  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];

    if (arg === '--parallel' || arg === 'parallel') {
      parallel = true;
      continue;
    }

    if (arg === '--help' || arg === '-h') {
      help = true;
      continue;
    }

    if (arg.startsWith('--jobs=')) {
      jobs = parseJobsValue(arg.slice('--jobs='.length));
      parallel = true;
      continue;
    }

    if (arg === '--jobs') {
      const next = argv[i + 1];
      if (next === undefined || next.startsWith('-')) {
        console.error('Missing value for --jobs. Expected --jobs=<n>.');
        printUsage();
        process.exit(1);
      }
      jobs = parseJobsValue(next);
      parallel = true;
      i++;
      continue;
    }

    if (arg.startsWith('--only=')) {
      only = parseOnlyValue(arg.slice('--only='.length));
      continue;
    }

    if (arg === '--only') {
      const next = argv[i + 1];
      if (next === undefined || next.startsWith('-')) {
        console.error('Missing value for --only. Expected --only=<pkg,...>.');
        printUsage();
        process.exit(1);
      }
      only = parseOnlyValue(next);
      i++;
      continue;
    }

    if (arg.startsWith('--timeout=')) {
      timeoutMs = parseTimeoutValue(arg.slice('--timeout='.length));
      continue;
    }

    if (arg === '--timeout') {
      const next = argv[i + 1];
      if (next === undefined || next.startsWith('-')) {
        console.error('Missing value for --timeout. Expected --timeout=<ms>.');
        printUsage();
        process.exit(1);
      }
      timeoutMs = parseTimeoutValue(next);
      i++;
      continue;
    }

    console.error(`Unknown argument: ${arg}`);
    printUsage();
    process.exit(1);
  }

  return {
    parallel,
    help,
    timeoutMs: timeoutMs ?? defaultTypeCheckTimeoutMs,
    jobs: jobs ?? Number.POSITIVE_INFINITY,
    only,
  };
}

/**
 * @param {string} raw
 * @returns {string[]}
 */
function parseOnlyValue(raw) {
  return raw.split(',').map((name) => name.trim()).filter(Boolean);
}

/**
 * @param {string} raw
 * @returns {number}
 */
function parseJobsValue(raw) {
  const parsed = Number(raw);
  if (!Number.isInteger(parsed) || parsed < 1) {
    console.error(`Invalid --jobs value "${raw}". Expected a positive integer.`);
    process.exit(1);
  }
  return parsed;
}

/**
 * @param {string} raw
 * @returns {number}
 */
function parseTimeoutValue(raw) {
  const parsed = Number(raw);
  if (!Number.isFinite(parsed) || parsed < 0 || !Number.isInteger(parsed)) {
    console.error(
      `Invalid --timeout value "${raw}". Expected a non-negative integer (milliseconds); use 0 to disable.`,
    );
    process.exit(1);
  }
  return parsed;
}

async function discoverMfeProjects() {
  // Every MFE package (listMfePackages: src-app/mfe_packages/<name>, a kit's
  // ../kits/<slug>/mfe and mfe-<part>) and every kit library package
  // (listKitLibraries: ../kits/<slug>/shell and shared), which no MFE build
  // checks.
  const entries = [...listMfePackages(repoRoot), ...listKitLibraries(repoRoot)];
  const projects = [];
  const missingTypeCheckScript = [];

  for (const entry of entries) {
    const cwd = entry.dir;
    const packageJsonPath = path.join(cwd, 'package.json');
    let packageJson;

    try {
      packageJson = JSON.parse(await readFile(packageJsonPath, 'utf8'));
    } catch {
      continue;
    }

    if (!packageJson?.scripts?.['type-check']) {
      missingTypeCheckScript.push(entry.name);
      continue;
    }

    projects.push({
      cwd,
      name: entry.name,
      packageName: typeof packageJson.name === 'string' ? packageJson.name : entry.name,
    });
  }

  return { projects, missingTypeCheckScript };
}

/**
 * Run the `type-check` npm script inside the project directory.
 *
 * In sequential mode stdout is inherited so the user sees Vitest-style live
 * output. In parallel mode we buffer stdout/stderr per project and flush it
 * with a clear header once the run completes, so concurrent runs don't
 * produce interleaved output that's impossible to read.
 *
 * A positive `timeoutMs` guards against a hung child: the process is sent
 * SIGTERM first, then SIGKILL after a 5 s grace window if it's still alive.
 * Passing `0` disables the timeout entirely.
 *
 * @param {{ cwd: string; name: string }} project
 * @param {{ buffered: boolean; timeoutMs: number }} options
 */
function runTypeCheck(project, { buffered, timeoutMs }) {
  return new Promise((resolve, reject) => {
    const child = spawn(npmCommand, ['run', 'type-check'], {
      cwd: project.cwd,
      // Node will not spawn a `.cmd` without a shell (CVE-2024-27980).
      shell: process.platform === 'win32',
      stdio: buffered ? ['ignore', 'pipe', 'pipe'] : 'inherit',
    });

    /** @type {Buffer[]} */
    const chunks = [];
    if (buffered) {
      child.stdout?.on('data', (chunk) => chunks.push(chunk));
      child.stderr?.on('data', (chunk) => chunks.push(chunk));
    }

    /** @type {NodeJS.Timeout | undefined} */
    let timer;
    /** @type {NodeJS.Timeout | undefined} */
    let killTimer;
    let timedOut = false;
    const clearTimers = () => {
      if (timer) clearTimeout(timer);
      if (killTimer) clearTimeout(killTimer);
    };

    if (timeoutMs > 0) {
      timer = setTimeout(() => {
        timedOut = true;
        // On Windows the child is a shell: killing it leaves npm/tsc under
        // it holding the pipes, so `close` would wait for them. Once the
        // shell has exited after a timeout, drop the pipes so `close` fires.
        child.once('exit', () => {
          child.stdout?.destroy();
          child.stderr?.destroy();
        });
        if (!child.killed) {
          child.kill('SIGTERM');
        }
        killTimer = setTimeout(() => {
          if (!child.killed) {
            child.kill('SIGKILL');
          }
        }, 5_000);
        killTimer.unref?.();
      }, timeoutMs);
      timer.unref?.();
    }

    child.on('error', (err) => {
      clearTimers();
      reject(err);
    });
    // `close`, not `exit`: buffered output may still be arriving at `exit`,
    // and its tail is usually the error.
    child.on('close', (code) => {
      clearTimers();
      const output = buffered ? Buffer.concat(chunks).toString('utf8') : '';

      if (code === 0 && !timedOut) {
        resolve({ output });
        return;
      }

      const reason = timedOut
        ? `timed out after ${timeoutMs}ms`
        : `exit code ${code ?? 'unknown'}`;
      const error = new Error(
        `Type-check failed for ${project.name} (${reason}).`,
      );
      // Attach buffered output so the parallel orchestrator can flush it
      // before printing the aggregated failure summary.
      // @ts-expect-error - adding ad-hoc field for parallel orchestrator.
      error.output = output;
      reject(error);
    });
  });
}

async function runSequential(projects, { timeoutMs }) {
  for (const project of projects) {
    console.log(`\n==> Type-checking ${project.name}`);
    await runTypeCheck(project, { buffered: false, timeoutMs });
  }
}

/**
 * Run the projects with at most `jobs` children at a time. Each child's output
 * is buffered and printed whole, under a header with its name and outcome, as
 * soon as it finishes -- so concurrent runs never interleave and a long run
 * shows progress. Every project runs even after a failure; the failures are
 * summarised at the end and make the run fail.
 *
 * @param {{ cwd: string; name: string }[]} projects
 * @param {{ timeoutMs: number; jobs: number }} options
 */
async function runParallel(projects, { timeoutMs, jobs }) {
  const width = Math.min(jobs, projects.length);
  console.log(
    `\n==> Type-checking ${projects.length} MFE package(s), ${width} at a time`,
  );

  /** @type {{ name: string; reason: unknown }[]} */
  const failures = [];
  let next = 0;
  let done = 0;

  async function worker() {
    while (next < projects.length) {
      const project = projects[next];
      next += 1;
      const started = Date.now();
      let output = '';
      let failed = false;
      try {
        ({ output } = await runTypeCheck(project, { buffered: true, timeoutMs }));
      } catch (reason) {
        failed = true;
        output = typeof reason === 'object' && reason && 'output' in reason
          ? /** @type {{ output: string }} */ (reason).output
          : '';
        failures.push({ name: project.name, reason });
      }
      done += 1;
      const seconds = ((Date.now() - started) / 1000).toFixed(1);
      console.log(
        `\n==> [${done}/${projects.length}] ${project.name}: ${failed ? 'FAILED' : 'ok'} (${seconds}s)`,
      );
      if (output) {
        process.stdout.write(output.endsWith('\n') ? output : `${output}\n`);
      }
      if (failed && !output) {
        const reason = failures[failures.length - 1].reason;
        console.log(reason instanceof Error ? reason.message : String(reason));
      }
    }
  }

  await Promise.all(Array.from({ length: width }, () => worker()));

  if (failures.length > 0) {
    const summary = failures.map((failure) => failure.name).join(', ');
    throw new Error(
      `Type-check failed for ${failures.length} MFE package(s): ${summary}.`,
    );
  }
}

async function main() {
  const { parallel, help, timeoutMs, jobs, only } = parseArgs(process.argv.slice(2));

  if (help) {
    printUsage();
    return;
  }

  const { projects, missingTypeCheckScript } = await discoverMfeProjects();

  if (missingTypeCheckScript.length > 0) {
    throw new Error(
      `Missing \`type-check\` script in MFE package(s): ${missingTypeCheckScript.join(', ')}.`,
    );
  }

  if (projects.length === 0) {
    console.log('No MFE packages with package.json found under src-app/mfe_packages.');
    return;
  }

  let selected = projects;
  if (only) {
    selected = selectOnly(projects, only);
    console.log(`Type-checking ${selected.length} of ${projects.length} package(s) (--only).`);
    if (selected.length === 0) return;
  }

  if (parallel) {
    await runParallel(selected, { timeoutMs, jobs });
  } else {
    await runSequential(selected, { timeoutMs });
  }
}

try {
  await main();
} catch (error) {
  console.error(error instanceof Error ? error.message : String(error));
  process.exit(1);
}
