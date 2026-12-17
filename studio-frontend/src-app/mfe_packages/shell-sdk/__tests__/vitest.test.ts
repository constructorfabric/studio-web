// defineKitMfeProject: which folders Vite may read for a kit's MFE, and how a
// kit's own overrides merge into the project.
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterAll, describe, expect, it } from 'vitest';
import { defineKitMfeProject, readableRoots } from '../vitest.js';

const sdkDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const base = realpathSync(mkdtempSync(path.join(tmpdir(), 'shell-sdk-vitest-')));
afterAll(() => rmSync(base, { recursive: true, force: true }));

/** A kit at `<base>/<name>` with an `mfe` folder; returns the MFE's folder. */
function kit(name: string): string {
  const mfe = path.join(base, name, 'mfe');
  mkdirSync(mfe, { recursive: true });
  return mfe;
}

describe('readableRoots', () => {
  it("is the MFE's folder, the SDK's and the owner of each node_modules on the way up", () => {
    const mfe = kit('own-repo');
    mkdirSync(path.join(base, 'own-repo', 'node_modules'));
    const roots = readableRoots(mfe);
    expect(roots).toContain(mfe);
    expect(roots).toContain(sdkDir);
    expect(roots).toContain(path.join(base, 'own-repo'));
  });

  it('follows a linked node_modules to the package that owns it', () => {
    const mfe = kit('linked');
    const portal = path.join(base, 'portal');
    mkdirSync(path.join(portal, 'node_modules'), { recursive: true });
    // A junction needs no privilege on Windows; elsewhere it is a plain link.
    symlinkSync(path.join(portal, 'node_modules'), path.join(base, 'linked', 'node_modules'), 'junction');
    const roots = readableRoots(mfe);
    expect(roots).toContain(portal);
    expect(roots).not.toContain(path.join(base, 'linked'));
  });
});

describe('defineKitMfeProject', () => {
  it('roots the project at the MFE and lets Vite read its readable roots', () => {
    const mfe = kit('plain');
    const config = defineKitMfeProject(mfe);
    expect(config.root).toBe(mfe);
    expect(config.server?.fs?.allow).toEqual(readableRoots(mfe));
    expect(config.test?.setupFiles).toEqual([path.join(sdkDir, 'vitest-setup.js')]);
  });

  it("merges a kit's overrides: lists add to the SDK's, values replace them", () => {
    const mfe = kit('overrides');
    const config = defineKitMfeProject(mfe, {
      test: { setupFiles: ['./own-setup.ts'], testTimeout: 5000, environment: 'happy-dom' },
    });
    expect(config.test?.setupFiles).toEqual([path.join(sdkDir, 'vitest-setup.js'), './own-setup.ts']);
    expect(config.test?.testTimeout).toBe(5000);
    expect(config.test?.environment).toBe('happy-dom');
    expect(config.test?.globals).toBe(true);
  });
});
