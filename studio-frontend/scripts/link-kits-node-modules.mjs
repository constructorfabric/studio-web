#!/usr/bin/env node
// A kit's packages live in the kit's own folder (`../kits/<slug>/mfe`,
// `mfe-<part>`, `shell`, `shared`: scripts/lib/kits-layout.mjs), and each is a
// workspace of this package (package.json `workspaces`). npm links it and
// installs nothing beside it: every dependency is hoisted into this package's
// node_modules. Node, Vite and tsc resolve a bare import by walking up from
// the importing file, and from `kits/<slug>/<package>` that walk never passes
// through `studio-frontend/`. So `kits/node_modules` is linked to this
// package's node_modules (a junction on Windows, which needs no privilege),
// after every install (`postinstall`). The link is git-ignored.
import { existsSync, lstatSync, realpathSync, rmSync, symlinkSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const target = resolve(here, '../node_modules');
const kits = resolve(here, '../../kits');

if (!existsSync(kits) || !existsSync(target)) process.exit(0);

const link = join(kits, 'node_modules');
let stat = null;
try {
  stat = lstatSync(link);
} catch {
  // absent
}
if (stat) {
  if (!stat.isSymbolicLink()) {
    // A junction reads as a symbolic link; a real folder is someone's own.
    console.warn(`link-kits-node-modules: ${link} is a real folder, left as it is`);
    process.exit(0);
  }
  let current = null;
  try {
    current = realpathSync(link);
  } catch {
    // dangling
  }
  if (current === realpathSync(target)) process.exit(0);
  rmSync(link, { force: true, recursive: false });
}
symlinkSync(target, link, process.platform === 'win32' ? 'junction' : 'dir');
