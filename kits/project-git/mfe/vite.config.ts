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
      name: 'activityMfe',
      filename: 'remoteEntry.js',
      // No type archive (@mf-types.zip): nothing consumes it, and generating it
      // ran tsc over the whole MFE on every build.
      dts: false,
      exposes: {
        './lifecycle': './src/lifecycle.tsx',
        './overview': './src/overview.tsx',
        './overviewPath': './src/overviewPath.tsx',
        './overviewLanguages': './src/overviewLanguages.tsx',
        // Project › Artifacts, carried over from projects-mfe, on an app of its own.
        './artifacts': './src/artifactsLifecycle.tsx',
        // The project frame's sources, carried over from projects-mfe: slot contributions.
        './sourcesList': './src/sources/sourcesListLifecycle.tsx',
        './settingsRepositories': './src/sources/repositoriesLifecycle.tsx',
        './overviewRepositories': './src/sources/overviewRepositoriesLifecycle.tsx',
        './sourcesWatch': './src/sources/sourcesWatchLifecycle.tsx',
      },
      // Empty shared config — MF 2.0's shared dep mechanism is bypassed.
      // Shared deps are externalized via rollupOptions.external and provided
      // at runtime by the handler's bare-specifier rewriting.
      shared: {},
      // mf-manifest.json must be generated alongside remoteEntry.js so that
      // MfeHandlerMF can discover expose chunk paths without regex-parsing the bundle.
      manifest: true,
    }),
    frontxMfGts(),
  ],
  build: {
    target: 'esnext',
    modulePreload: false,
    /** Default Vite prod behavior; MfeHandlerMF integration test asserts compatibility. */
    minify: true,
    /*
     * OFF with several exposes, as in projects-mfe and product-mfe: Rollup
     * lifts what the entries share (the project path's styles, the ui-kit
     * rules) into a common chunk whose CSS `mf-manifest.json` credits to no
     * expose, and the handler never injects it into the shadow root.
     */
    cssCodeSplit: false,
    rollupOptions: {
      // Preserve bare specifiers for shared deps in the output chunks.
      // The handler rewrites these to blob URLs at runtime.
      external: sharedDeps,
    },
  },
});
