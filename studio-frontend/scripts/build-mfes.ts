#!/usr/bin/env node

/**
 * Build all MFE packages: one at a time, or at most N at a time with
 * `--jobs=<n>` or MFE_BUILD_JOBS=<n> (CI's test-frontend sets 3).
 * Called by the build and dev scripts before generate:mfe-manifests.
 */

import { buildMfes, getMFEPackages } from './lib/mfe-tools.js';

function buildJobs(): number {
  const flag = process.argv.slice(2).find((arg) => arg.startsWith('--jobs='));
  const raw = flag ? flag.slice('--jobs='.length) : process.env.MFE_BUILD_JOBS;
  if (raw === undefined || raw === '') return 1;
  const jobs = Number(raw);
  if (!Number.isInteger(jobs) || jobs < 1) {
    throw new Error(`Invalid MFE build jobs "${raw}"; expected a positive integer.`);
  }
  return jobs;
}

async function main() {
  const mfes = getMFEPackages();

  if (mfes.length === 0) {
    console.log('ℹ️  No MFE packages found in src-app/mfe_packages/ or ../kits/<slug>/mfe and mfe-<part>, skipping MFE build.');
    return;
  }

  console.log(`Found ${mfes.length} MFE package(s):`);
  mfes.forEach((mfe) => console.log(`  - ${mfe.name}`));
  console.log();

  await buildMfes(mfes, { jobs: buildJobs() });
}

main().catch((err) => {
  console.error('❌ MFE build failed:', err instanceof Error ? err.message : String(err));
  process.exit(1);
});
