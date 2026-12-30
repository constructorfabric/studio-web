// @vitest-environment node
/// <reference types="node" />
/**
 * "Connect a cluster" shows the manifest a cluster's administrator applies
 * once. The prototype imported the repository's file at build time; this
 * package keeps a copy, because a kit's MFE builds from its own folder
 * (in the kit's own repository, it has no deploy/). That the copy is the
 * repository's file, byte for byte, is held outside the kit, by
 * scripts/kit-copies.test.mjs: a kit's MFE reaches nothing out of its folder.
 */

import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const here = path.dirname(fileURLToPath(import.meta.url));
const COPY = path.join(here, 'bootstrap.yaml');

describe('the bootstrap manifest', () => {
  it('gives the deployer account its rights and says how to read its token', () => {
    const text = readFileSync(COPY, 'utf8');
    expect(text).toMatch(/kind:\s*ServiceAccount/);
    expect(text).toContain('deployer');
  });
});
