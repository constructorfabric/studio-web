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
      name: 'assistantMfe',
      filename: 'remoteEntry.js',
      // No type archive (@mf-types.zip): nothing consumes it, and generating it
      // ran tsc over the whole MFE on every build.
      dts: false,
      exposes: {
        './lifecycle': './src/lifecycle.tsx',
        // Second entry: the model keys kept in the person's profile, the kit's
        // section of Profile › Your connections (the shell's
        // `admin.profile.connections` slot; its own lifecycle: one singleton holds one root).
        './profileKeysLifecycle': './src/profileKeysLifecycle.tsx',
      },
      // Empty shared config — MF 2.0's shared dep mechanism is bypassed.
      // Shared deps are externalized via rollupOptions.external and provided
      // at runtime by the handler's bare-specifier rewriting.
      shared: {},
      // mf-manifest.json must be generated alongside remoteEntry.js so that
      // MfeHandlerMF can discover expose chunk paths without regex-parsing the bundle.
      manifest: true,
      // The one stylesheet goes to every entry, as in the vendor-code kit's MFE.
      bundleAllCSS: true,
    }),
    frontxMfGts(),
  ],
  build: {
    target: 'esnext',
    modulePreload: false,
    /** Default Vite prod behavior; MfeHandlerMF integration test asserts compatibility. */
    minify: true,
    /*
     * OFF with two exposes, as in the vendor-code kit's MFE: Rollup would lift
     * the parts the entries share into a common chunk whose CSS
     * `mf-manifest.json` credits to neither expose, and the handler would
     * never inject it.
     */
    cssCodeSplit: false,
    rollupOptions: {
      // Preserve bare specifiers for shared deps in the output chunks.
      // The handler rewrites these to blob URLs at runtime.
      external: sharedDeps,
    },
  },
});
