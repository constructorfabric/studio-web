#!/usr/bin/env node

/** Copy built MFE remotes into the host Vite output for a single deployable image. */

import { cpSync, existsSync, mkdirSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { listMfePackages } from './lib/kits-layout.mjs';

const projectRoot = process.cwd();
const outputRoot = join(projectRoot, 'dist', 'mfes');

rmSync(outputRoot, { recursive: true, force: true });
mkdirSync(outputRoot, { recursive: true });

// Every MFE package with a manifest (listMfePackages: src-app/mfe_packages/<name>,
// a kit's ../kits/<slug>/mfe and mfe-<part>), by package name.
const packages = listMfePackages(projectRoot).filter((p) => existsSync(join(p.dir, 'mfe.json')));

for (const { name: packageName, dir } of packages) {
  const source = join(dir, 'dist');
  if (!existsSync(source)) {
    throw new Error(`[${packageName}] dist directory not found; build the MFE first`);
  }
  cpSync(source, join(outputRoot, packageName), { recursive: true });
  console.log(`Packaged /mfes/${packageName}/`);
}

console.log(`Packaged ${packages.length} MFE remote(s) into ${outputRoot}`);
