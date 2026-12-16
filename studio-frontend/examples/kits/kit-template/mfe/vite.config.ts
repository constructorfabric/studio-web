// The kit's bundle: the same Module Federation build every Studio MFE uses,
// written into `dist/`, which the publish workflow packs. The shell provides
// the shared dependencies at run time, so they stay external and are pinned
// in package.json to the versions of the Studio SDK (kit-sdk.json's
// `shared`); everything else, @constructor-studio/mfe-shared and the ui-kit
// included, travels inside the bundle.
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { federation } from '@module-federation/vite';
import { frontxMfGts } from '@gears-frontx/frontx-template-shell/build/mf-gts';

/**
 * kit-sdk.json's `shared`: what the shell provides (the shell SDK's contract).
 * Keep the two lists alike. From SDK 0.2.0, `sharedExternals()` from
 * `@constructor-studio/shell-sdk/vite` replaces this list.
 */
const sharedDeps = [
  'react',
  'react-dom',
  '@gears-frontx/react',
  '@gears-frontx/framework',
  '@gears-frontx/state',
  '@gears-frontx/mfes',
  '@gears-frontx/routing',
  '@gears-frontx/gts-plugin',
  '@gears-frontx/api',
  '@gears-frontx/i18n',
  '@tanstack/react-query',
  '@reduxjs/toolkit',
  'react-redux',
];

export default defineConfig({
  plugins: [
    react(),
    federation({
      // A JavaScript identifier, unique among the kits a Studio loads.
      name: 'myKit',
      filename: 'remoteEntry.js',
      // No type archive (@mf-types.zip): nothing consumes it.
      dts: false,
      exposes: {
        './lifecycle': './src/lifecycle.tsx',
      },
      // Shared deps are externalized below and provided by the shell's
      // handler at run time, exactly as for a built-in MFE.
      shared: {},
      manifest: true,
    }),
    // Writes dist/mfe-manifest.json from mfe.json.
    frontxMfGts(),
  ],
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    target: 'esnext',
    modulePreload: false,
    minify: true,
    cssCodeSplit: true,
    rollupOptions: {
      external: sharedDeps,
    },
  },
});
