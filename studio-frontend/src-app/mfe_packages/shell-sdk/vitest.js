// The Vitest project of a kit's micro-frontend, the same in this repository
// and in the kit's own: jsdom, React, the ui-kit transformed (its ESM imports
// CSS), and the SDK's setup file, which cleans up after every test.
//
//   // vitest.config.ts
//   import path from 'node:path';
//   import { fileURLToPath } from 'node:url';
//   import { defineKitMfeProject } from '@constructor-studio/shell-sdk/vitest';
//   export default defineKitMfeProject(path.dirname(fileURLToPath(import.meta.url)));
//
// Needs `vitest`, `@vitejs/plugin-react`, `jsdom` and `@testing-library/react`
// in the kit's devDependencies (the package's optional peers).
//
// The portal's own MFEs run under `src-app/vitest.mfe.base.ts` instead: that
// file is also rendered into the FrontX scaffold, which has no shell SDK, so it
// cannot build on this one, and this one is published, so it cannot import the
// portal's `vitest.shared.ts`. The values both must agree on (environment,
// timeout, worker flags, includes, excludes, the inlined ui-kit) are pinned to
// the portal's by `studio-frontend/__tests__/kit-mfe-vitest.test.ts`.

import { existsSync, realpathSync } from 'node:fs';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';
import react from '@vitejs/plugin-react';
import { defineConfig, mergeConfig } from 'vitest/config';

const sdkDir = path.dirname(fileURLToPath(import.meta.url));

/** Node 25+ warns on its own Web Storage in workers; jsdom's is the one used. */
export function workerExecArgv() {
  const major = Number.parseInt(process.versions.node.split('.')[0] ?? '0', 10);
  return major < 25 ? [] : ['--no-experimental-webstorage'];
}

/**
 * Where Vite may read files from for the MFE in `rootDir`: its own folder,
 * the SDK's, and the package that owns each `node_modules` the MFE resolves
 * through. In a kit's own repository that is the kit; in Studio's, a kit's
 * `node_modules` is a link into the portal's (`kits/node_modules`), and
 * `?inline` stylesheets are read from there.
 * @param {string} rootDir
 */
export function readableRoots(rootDir) {
  const roots = new Set([rootDir, sdkDir]);
  for (let dir = rootDir; ; dir = path.dirname(dir)) {
    const modules = path.join(dir, 'node_modules');
    if (existsSync(modules)) roots.add(path.dirname(realpathSync(modules)));
    if (path.dirname(dir) === dir) break;
  }
  return [...roots];
}

/**
 * The Vitest config of the MFE in `rootDir`, merged with `overrides`.
 * @param {string} rootDir
 * @param {import('vitest/config').ViteUserConfig} [overrides]
 */
export function defineKitMfeProject(rootDir, overrides = {}) {
  return mergeConfig(
    defineConfig({
      root: rootDir,
      plugins: [react()],
      resolve: { dedupe: ['react', 'react-dom'] },
      server: { fs: { allow: readableRoots(rootDir) } },
      test: {
        globals: true,
        environment: 'jsdom',
        // Worker threads start faster than forks; `overrides` can set
        // `pool: 'forks'` for an MFE whose tests need a process of their own.
        pool: 'threads',
        passWithNoTests: false,
        server: { deps: { inline: [/@gears-frontx\/ui-kit/] } },
        execArgv: workerExecArgv(),
        // The first test of a file pays the cold import of the inlined ui-kit
        // and the whole MFE.
        testTimeout: 30000,
        setupFiles: [path.join(sdkDir, 'vitest-setup.js')],
        include: [
          '__tests__/**/*.test.{ts,tsx}',
          '__tests__/**/*.spec.{ts,tsx}',
          'src/**/*.test.{ts,tsx}',
          'src/**/*.spec.{ts,tsx}',
        ],
        exclude: ['**/__test-utils__/**', '**/node_modules/**', '**/dist/**'],
      },
    }),
    overrides,
  );
}
