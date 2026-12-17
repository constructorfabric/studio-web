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
  /** The package's folder: src-app/mfe_packages/<name> or ../kits/<slug>/mfe. */
  dir: string;
}

// Scan src-app/mfe_packages/ and each ../kits/<slug>/mfe
// (scripts/lib/kits-layout.mjs) and extract the port from each package's
// scripts.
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

/** Build MFE packages sequentially using vite build in each package directory. */
export async function buildMfesSequentially(mfes: MfeInfo[]): Promise<void> {
  if (mfes.length === 0) return;

  console.log('📦 Building MFE packages...\n');

  // Invoke Vite through Node instead of spawning npx.cmd. Windows cannot spawn
  // .cmd files directly without a shell (EINVAL), while enabling a shell would
  // reintroduce command parsing. The checked-in dependency is both portable
  // and deterministic.
  if (!existsSync(VITE_CLI)) {
    throw new Error(`Vite CLI not found at ${VITE_CLI}; run npm ci first`);
  }
  for (const mfe of mfes) {
    await new Promise<void>((resolve, reject) => {
      // --manifest: Vite's chunk graph, from which every expose's CSS is completed below.
      const proc = spawn(process.execPath, [VITE_CLI, 'build', '--manifest'], {
        stdio: 'inherit',
        cwd: mfe.dir,
      });
      proc.on('error', reject);
      proc.on('exit', (code) => {
        if (code === 0) {
          completeExposeCssIn(join(mfe.dir, 'dist'));
          resolve();
        } else reject(new Error(`MFE build failed for ${mfe.name} with exit code ${code}`));
      });
    });
  }

  console.log('\n✅ All MFE packages built successfully.\n');
}
