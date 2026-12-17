// A kit's MFE builds from its own folder, so a repository file it shows is
// kept inside the kit as a copy. Each copy must stay the repository's file,
// byte for byte (line endings aside): a change to the file is copied into the
// kit in the same change. Held here, outside the kit, because a kit's MFE
// reaches nothing out of its folder (scripts/shared-contract.test.mjs).
//
//   node --test scripts/kit-copies.test.mjs

import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');

/** [the kit's copy, the repository's file], both from the repository root. */
const COPIES = [
  ['kits/delivery/mfe/src/assets/bootstrap.yaml', 'deploy/k8s/studio-environments/bootstrap.yaml'],
];

const read = (rel) => readFileSync(join(root, rel), 'utf8').replace(/\r\n/g, '\n');

for (const [copy, source] of COPIES) {
  test(`${copy} is ${source}`, () => {
    assert.equal(read(copy), read(source), `${copy} drifted from ${source}: copy the file again`);
  });
}
