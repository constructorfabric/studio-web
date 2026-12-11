import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig, mergeConfig } from 'vitest/config';
import react from '@vitejs/plugin-react';
import {
  COVERAGE_EXCLUDE,
  COVERAGE_THRESHOLDS,
  DEFAULT_TEST_EXCLUDE,
  SHARED_VITEST_SETUP_FILES,
  TEST_INCLUDE_TSX,
  vitestNodeWorkerExecArgv,
} from '../vitest.shared';

const __dirname = path.dirname(fileURLToPath(import.meta.url));

// @cpt-dod:cpt-frontx-dod-framework-composition-reexports:p1

/**
 * Shared test-only helpers live at the top-level `src/__test-utils__/` boundary
 * so host and MFE tests consume the same helpers without coupling to the
 * `src/mfe_packages/shared/` runtime tree.
 */
const frontxTestUtilsRoot = path.resolve(__dirname, './__test-utils__');

// @cpt-begin:cpt-frontx-dod-framework-composition-reexports:p1:inst-mfe-vitest-base-config
export const mfeVitestBaseConfig = defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      '@frontx-test-utils': frontxTestUtilsRoot,
    },
    dedupe: ['react', 'react-dom'],
  },
  test: {
    globals: true,
    environment: 'jsdom',
    passWithNoTests: false,
    server: {
      deps: {
        // ui-kit's ESM imports its per-component CSS chunks; externalized
        // deps load through Node's native ESM loader, which cannot import
        // .css — inline the kit so Vite's transform pipeline handles it.
        inline: [/@gears-frontx\/ui-kit/],
      },
    },
    execArgv: vitestNodeWorkerExecArgv(),
    // The inlined ui-kit is transformed per test file and grew from 20 to 63
    // components in 0.4, which alone spends seconds before a test body runs.
    // The first test of a file also pays the cold import of the whole MFE
    // (`await import('./lifecycle')`), which took over 15 s on a loaded CI
    // runner while the same file passed elsewhere.
    testTimeout: 30000,
    setupFiles: [...SHARED_VITEST_SETUP_FILES],
    include: [...TEST_INCLUDE_TSX],
    exclude: [...DEFAULT_TEST_EXCLUDE],
    coverage: {
      provider: 'v8',
      reporter: ['text', 'json', 'html'],
      exclude: [...COVERAGE_EXCLUDE],
      thresholds: { ...COVERAGE_THRESHOLDS },
    },
  },
});
// @cpt-end:cpt-frontx-dod-framework-composition-reexports:p1:inst-mfe-vitest-base-config

// @cpt-begin:cpt-frontx-dod-framework-composition-reexports:p1:inst-mfe-vitest-define-project
export function defineMfeProject(rootDir: string) {
  return mergeConfig(
    mfeVitestBaseConfig,
    defineConfig({
      root: rootDir,
      // A kit's MFE lives in its kit's folder (`kits/<slug>/mfe`), outside
      // this package, where Vite would not serve the shared setup file and
      // test utilities from: allow the package's root beside the MFE's.
      server: { fs: { allow: [rootDir, path.resolve(__dirname, '..')] } },
    }),
  );
}
// @cpt-end:cpt-frontx-dod-framework-composition-reexports:p1:inst-mfe-vitest-define-project
