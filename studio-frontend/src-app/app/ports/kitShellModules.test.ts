// @vitest-environment node
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { listKitLibraries } from '../../../scripts/lib/kits-layout.mjs';
import { kitShellModules } from './kitShellModules';

/** studio-frontend: where listKitLibraries finds the kits' shell packages. */
const FRONTEND = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');

describe("the kits' shell modules main.tsx runs", () => {
  it("are every kit's shell package, each its src/index.ts", () => {
    const shellPackages = listKitLibraries(FRONTEND)
      .filter(({ dir }) => path.basename(dir) === 'shell')
      .map(({ kit }) => kit)
      .sort();
    const collected = Object.keys(kitShellModules)
      .map((file) => /(?:^|\/)kits\/([^/]+)\/shell\/src\/index\.ts$/.exec(file)?.[1] ?? file)
      .sort();
    expect(collected).toEqual(shellPackages);
  });

  it('each give contributeKits a function to run', () => {
    expect(
      Object.entries(kitShellModules)
        .filter(([, module]) => typeof module.default !== 'function')
        .map(([file]) => file)
    ).toEqual([]);
  });
});
