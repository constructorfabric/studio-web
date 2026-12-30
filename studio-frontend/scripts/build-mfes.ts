#!/usr/bin/env node

/**
 * Build all MFE packages: one at a time, or at most N at a time with
 * `--jobs=<n>` or MFE_BUILD_JOBS=<n> (CI's test-frontend sets 3).
 * Called by the build and dev scripts before generate:mfe-manifests.
 */

import { buildJobs, buildMfes, getMFEPackages } from './lib/mfe-tools.js';

async function main() {
  const mfes = getMFEPackages();

  if (mfes.length === 0) {
    console.log('ℹ️  No MFE packages found in src-app/mfe_packages/ or ../kits/<slug>/mfe and mfe-<part>, skipping MFE build.');
    return;
  }

  console.log(`Found ${mfes.length} MFE package(s):`);
  mfes.forEach((mfe) => console.log(`  - ${mfe.name}`));
  console.log();

  await buildMfes(mfes, { jobs: buildJobs(process.argv.slice(2), process.env) });
}

main().catch((err) => {
  console.error('❌ MFE build failed:', err instanceof Error ? err.message : String(err));
  process.exit(1);
});
