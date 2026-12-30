#!/usr/bin/env node

/**
 * Shared MFE package discovery and build utilities.
 * Used by dev-all.ts (build + preview) and build-mfes.ts (build only).
 */

import { spawn } from 'child_process';
import { existsSync, readFileSync } from 'fs';
import { join } from 'path';
import { completeExposeCssIn } from './expose-css.js';
import { listMfePackages } from './kits-layout.mjs';

export const MFE_PACKAGES_DIR = join(process.cwd(), 'src-app/mfe_packages');
const VITE_CLI = join(process.cwd(), 'node_modules', 'vite', 'bin', 'vite.js');

// Packages to skip (shared libraries, hidden dirs)
const EXCLUDED_PACKAGES = new Set(['shared', 'shell-sdk']);

export interface MfeInfo {
  name: string;
  port: number;
  /** The package's folder: src-app/mfe_packages/<name>, or a kit's ../kits/<slug>/mfe or mfe-<part>. */
  dir: string;
}

// Every MFE package listMfePackages finds (scripts/lib/kits-layout.mjs), with
// the port from each package's scripts.
export function getMFEPackages(): MfeInfo[] {
  const mfes: MfeInfo[] = [];

  for (const pkg of listMfePackages(process.cwd())) {
    if (EXCLUDED_PACKAGES.has(pkg.name)) continue;

    const pkgJsonPath = join(pkg.dir, 'package.json');
    if (!existsSync(pkgJsonPath)) continue;

    try {
      const pkgJson = JSON.parse(readFileSync(pkgJsonPath, 'utf-8')) as {
        scripts?: Record<string, string>;
      };
      const scripts = pkgJson.scripts ?? {};

      // Try preview first (stable port source), fall back to dev
      const portSource = scripts['preview'] ?? scripts['dev'] ?? '';
      const portMatch = portSource.match(/--port\s+(\d+)/);

      if (!portMatch) {
        console.warn(`⚠️  Could not find --port in scripts for ${pkg.name}, skipping`);
        continue;
      }

      mfes.push({ name: pkg.name, port: parseInt(portMatch[1], 10), dir: pkg.dir });
    } catch (e) {
      console.warn(`⚠️  Failed to read package.json for ${pkg.name}:`, e);
    }
  }

  return mfes;
}

/**
 * How many MFE builds may run at once: `--jobs=<n>` in `argv`, else
 * MFE_BUILD_JOBS in `env`, else 1. Anything but a positive integer throws.
 */
export function buildJobs(argv: readonly string[], env: NodeJS.ProcessEnv): number {
  const flag = argv.find((arg) => arg.startsWith('--jobs='));
  const raw = flag ? flag.slice('--jobs='.length) : env.MFE_BUILD_JOBS;
  if (raw === undefined || raw === '') return 1;
  const jobs = Number(raw);
  if (!Number.isInteger(jobs) || jobs < 1) {
    throw new Error(`Invalid MFE build jobs "${raw}"; expected a positive integer.`);
  }
  return jobs;
}

/** Build MFE packages sequentially using vite build in each package directory. */
export async function buildMfesSequentially(mfes: MfeInfo[]): Promise<void> {
  await buildMfes(mfes, { jobs: 1 });
}

/**
 * Build MFE packages with `vite build` in each package directory, at most
 * `jobs` at a time. One at a time (`jobs: 1`, as dev:all builds) the output
 * streams live and the first failed build stops the call. With more, each
 * build's output is buffered and printed whole under its name as it finishes,
 * so concurrent builds never interleave, and every build runs even after one
 * fails: the failures are summarised at the end and fail the call.
 */
export async function buildMfes(mfes: MfeInfo[], { jobs }: { jobs: number }): Promise<void> {
  if (mfes.length === 0) return;

  // Invoke Vite through Node instead of spawning npx.cmd. Windows cannot spawn
  // .cmd files directly without a shell (EINVAL), while enabling a shell would
  // reintroduce command parsing. The checked-in dependency is both portable
  // and deterministic.
  if (!existsSync(VITE_CLI)) {
    throw new Error(`Vite CLI not found at ${VITE_CLI}; run npm ci first`);
  }

  const width = Math.max(1, Math.min(jobs, mfes.length));
  const buffered = width > 1;
  console.log(`📦 Building ${mfes.length} MFE package(s)${buffered ? `, ${width} at a time` : ''}...\n`);

  const failures: string[] = [];
  let next = 0;
  let done = 0;

  const buildOne = (mfe: MfeInfo) =>
    new Promise<string>((resolve, reject) => {
      // --manifest: Vite's chunk graph, from which every expose's CSS is completed below.
      const proc = spawn(process.execPath, [VITE_CLI, 'build', '--manifest'], {
        stdio: buffered ? ['ignore', 'pipe', 'pipe'] : 'inherit',
        cwd: mfe.dir,
      });
      const chunks: Buffer[] = [];
      proc.stdout?.on('data', (chunk: Buffer) => chunks.push(chunk));
      proc.stderr?.on('data', (chunk: Buffer) => chunks.push(chunk));
      proc.on('error', reject);
      // `close`, not `exit`: the piped output may still be arriving at `exit`,
      // and its tail is usually the error.
      proc.on('close', (code) => {
        const output = Buffer.concat(chunks).toString('utf8');
        if (code === 0) {
          completeExposeCssIn(join(mfe.dir, 'dist'));
          resolve(output);
        } else {
          reject(Object.assign(new Error(`MFE build failed for ${mfe.name} with exit code ${code}`), { output }));
        }
      });
    });

  async function worker(): Promise<void> {
    while (next < mfes.length) {
      const mfe = mfes[next];
      next += 1;
      const started = Date.now();
      let output = '';
      let failed = false;
      try {
        output = await buildOne(mfe);
      } catch (err) {
        failed = true;
        output = (err as { output?: string }).output ?? '';
        failures.push(mfe.name);
        if (!output) output = err instanceof Error ? err.message : String(err);
        if (!buffered) throw err;
      }
      done += 1;
      if (buffered) {
        const seconds = ((Date.now() - started) / 1000).toFixed(1);
        console.log(`\n==> [${done}/${mfes.length}] ${mfe.name}: ${failed ? 'FAILED' : 'ok'} (${seconds}s)`);
        if (output) process.stdout.write(output.endsWith('\n') ? output : `${output}\n`);
      }
    }
  }

  await Promise.all(Array.from({ length: width }, () => worker()));

  if (failures.length > 0) {
    throw new Error(`MFE build failed for ${failures.length} package(s): ${failures.join(', ')}`);
  }

  console.log('\n✅ All MFE packages built successfully.\n');
}
