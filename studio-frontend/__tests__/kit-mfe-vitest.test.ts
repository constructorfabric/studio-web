// A kit's MFE project (`@constructor-studio/shell-sdk/vitest`) and a portal
// MFE's (`src-app/vitest.mfe.base.ts`) are two files: the SDK is published and
// cannot import the portal's `vitest.shared.ts`, and the portal's base is
// rendered into the FrontX scaffold, which has no SDK. What both must agree on
// is pinned here, so a change to one that misses the other fails.
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { defineKitMfeProject, workerExecArgv } from '../src-app/mfe_packages/shell-sdk/vitest.js';
import { mfeVitestBaseConfig } from '../src-app/vitest.mfe.base';
import { DEFAULT_TEST_EXCLUDE, TEST_INCLUDE_TSX, vitestNodeWorkerExecArgv } from '../vitest.shared';

const HERE = path.dirname(fileURLToPath(import.meta.url));

describe("a kit's MFE project keeps the portal MFE's test defaults", () => {
  const kit = defineKitMfeProject(HERE);
  const portal = mfeVitestBaseConfig;

  it('runs the same workers', () => {
    expect(workerExecArgv()).toEqual(vitestNodeWorkerExecArgv());
    expect(kit.test?.execArgv).toEqual(portal.test?.execArgv);
  });

  it('has the same environment, pool, timeout and test files', () => {
    for (const key of ['globals', 'environment', 'pool', 'passWithNoTests', 'testTimeout'] as const) {
      expect(kit.test?.[key], key).toEqual(portal.test?.[key]);
    }
    expect(kit.test?.include).toEqual([...TEST_INCLUDE_TSX]);
    expect(kit.test?.exclude).toEqual([...DEFAULT_TEST_EXCLUDE]);
  });

  it('dedupes React and transforms the same ui-kit', () => {
    expect(kit.resolve?.dedupe).toEqual(portal.resolve?.dedupe);
    expect(String(kit.test?.server?.deps?.inline)).toEqual(String(portal.test?.server?.deps?.inline));
  });
});
