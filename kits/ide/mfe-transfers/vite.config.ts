// @cpt-dod:cpt-frontx-dod-mfe-isolation-mf-vite-plugin:p1
// @cpt-flow:cpt-frontx-flow-mfe-isolation-build-v2:p2
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { federation } from '@module-federation/vite';
import { frontxMfGts } from '@gears-frontx/frontx-template-shell/build/mf-gts';
import { sharedExternals } from '@constructor-studio/shell-sdk/vite';

/** The shell SDK's shared singletons: the shell provides them, the bundle never carries them. */
const sharedDeps = sharedExternals();

export default defineConfig({
  plugins: [
    react(),
    federation({
      name: 'ideTransfersMfe',
      filename: 'remoteEntry.js',
      // No type archive (@mf-types.zip): nothing consumes it.
      dts: false,
      exposes: {
        // The one entry: "Downloads to review" in the Inbox (`organization.inbox.content`).
        './lifecycle': './src/lifecycle.tsx',
      },
      // Empty shared config: shared deps are externalized via
      // rollupOptions.external and provided at runtime by the handler.
      shared: {},
      // mf-manifest.json beside remoteEntry.js, for MfeHandlerMF.
      manifest: true,
    }),
    frontxMfGts(),
  ],
  build: {
    target: 'esnext',
    modulePreload: false,
    /** Default Vite prod behavior; MfeHandlerMF integration test asserts compatibility. */
    minify: true,
    cssCodeSplit: true,
    rollupOptions: {
      // Preserve bare specifiers for shared deps; the handler rewrites them at runtime.
      external: sharedDeps,
    },
  },
});
