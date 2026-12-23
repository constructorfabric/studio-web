import { defineConfig, loadEnv, searchForWorkspaceRoot, type Plugin, type PreviewServer, type ViteDevServer } from 'vite';
import react from '@vitejs/plugin-react';
import { federation } from '@module-federation/vite';
import path from 'path';
import { readFileSync } from 'fs';
import { renderRuntimeEnv, resolveStand, standProxy, type Stand } from './scripts/lib/stands';
import { SHARED_MODULES } from './src-app/mfe_packages/shell-sdk/contract.js';

/**
 * The version of each module the shell shares with a kit's bundle (the shell
 * SDK's contract, `src-app/mfe_packages/shell-sdk/contract.js`), as installed
 * for this build: what a runtime kit's refusal tile names beside the range
 * (`src-app/app/mfe/kitShared.ts`).
 */
function sharedVersions(): Record<string, string> {
  const out: Record<string, string> = {};
  for (const name of SHARED_MODULES) {
    try {
      const manifest = JSON.parse(readFileSync(path.resolve(__dirname, 'node_modules', name, 'package.json'), 'utf8'));
      if (typeof manifest.version === 'string') out[name] = manifest.version;
    } catch {
      // Not installed here: the shell does not check that module.
    }
  }
  return out;
}

/**
 * The `version` of a Cargo manifest's `[package]` table: its lines read one by
 * one from the `[package]` header to the next table header, so a key above
 * `version` with an array or a `[` in a comment does not hide it. Null when the
 * table has no literal version (`version.workspace = true`, say).
 */
function cargoPackageVersion(source: string): string | null {
  let inPackage = false;
  for (const raw of source.split(/\r?\n/)) {
    const line = raw.trim();
    // A table header (`[package]`, `[dependencies]`, `[[bin]]`) is a whole
    // line of a bare dotted name in brackets, a comment after it at most; a
    // line of a multi-line array (`["a", "b"],`) is not one.
    const header = /^\[\[?\s*([A-Za-z0-9_.-]+)\s*\]\]?\s*(#.*)?$/.exec(line);
    if (header) {
      inPackage = header[1] === 'package' && !line.startsWith('[[');
      continue;
    }
    if (!inPackage) continue;
    const found = /^version\s*=\s*"([^"]+)"/.exec(line);
    if (found) return found[1];
  }
  return null;
}

/**
 * The Studio version this shell is built with: studio-backend's own (its
 * `Cargo.toml`), which a kit's `studio` range is held against at load
 * (`src-app/app/mfe/kitStudio.ts`). Null when the backend's manifest is not
 * beside this folder; the shell then does not check the range. A manifest that
 * is there but whose version cannot be read is said aloud, since the shell
 * would otherwise stop checking every kit's range in silence.
 */
function studioVersion(): string | null {
  const manifest = path.resolve(__dirname, '..', 'studio-backend', 'Cargo.toml');
  let source: string;
  try {
    source = readFileSync(manifest, 'utf8');
  } catch {
    return null;
  }
  const version = cargoPackageVersion(source);
  if (version === null) {
    console.warn(`vite.config: no [package] version read from ${manifest}; kits' studio ranges will not be checked`);
  }
  return version;
}

/**
 * The dev server stands in for the container (ADR-0031): what nginx and
 * `docker/10-runtime-env.sh` do for a deployed portal — carry the backend
 * paths to a backend, and tell the bundle which IdP to sign in against — Vite
 * does here for the stand `STUDIO_STAND` names (`scripts/lib/stands.ts`). The
 * proxy is `standProxy`; this plugin is the `/env.js`, served ahead of the
 * placeholder in `public/env.js` — which stays, for `vite build`.
 *
 * `vite preview` gets both as well: Vite resolves it as `serve` and hands it
 * `server.proxy`, so a built bundle previewed here faces the same stand the
 * dev server would, with the issuer to match rather than the placeholder's
 * none.
 */
function standRuntimeEnv(stand: Stand, shadowed: string[]): Plugin {
  const serve = (server: ViteDevServer | PreviewServer) => {
    server.middlewares.use('/env.js', (_req, res) => {
      res.setHeader('Content-Type', 'text/javascript; charset=utf-8');
      res.setHeader('Cache-Control', 'no-store');
      res.end(renderRuntimeEnv(stand));
    });
    const printUrls = server.printUrls.bind(server);
    server.printUrls = () => {
      printUrls();
      server.config.logger.info(`  ➜  Stand:   ${stand.name} → ${stand.url} (issuer ${stand.issuer})`);
      if (shadowed.length) {
        server.config.logger.warn(
          `  ➜  ${shadowed.join(', ')} set but not read: /env.js carries the stand's issuer and client id`,
        );
      }
    };
  };
  return { name: 'studio-stand-runtime-env', apply: 'serve', configureServer: serve, configurePreviewServer: serve };
}

// https://vitejs.dev/config/
export default defineConfig(({ command, mode }) => {
  // STUDIO_* from the shell and from .env / .env.local; `envPrefix` stays
  // VITE_, so none of it reaches the bundle. A server has a stand — the dev
  // server, and preview; a build is pointed at one by the container it ends
  // up in. A VITE_OIDC_* value would reach the bundle only to be shadowed by
  // /env.js, so the server says when it sees one.
  const stand = command === 'serve' ? resolveStand(loadEnv(mode, __dirname, 'STUDIO_')) : null;
  const shadowed = stand ? Object.keys(loadEnv(mode, __dirname, 'VITE_OIDC_')) : [];

  return {
    define: {
      __STUDIO_SHARED_VERSIONS__: JSON.stringify(sharedVersions()),
      __STUDIO_VERSION__: JSON.stringify(studioVersion()),
    },
    server: {
      port: 5173,
      proxy: stand ? standProxy(stand) : undefined,
      // The kits' shell modules (`kits/<slug>/shell`, beside this folder) are
      // part of the shell's bundle (`main.tsx`): the dev server reads them too.
      fs: { allow: [searchForWorkspaceRoot(__dirname), path.resolve(__dirname, '..', 'kits')] },
    },
    plugins: [
      react(),
      ...(stand ? [standRuntimeEnv(stand, shadowed)] : []),
      federation({
        name: 'host',
        shared: {
          react: { singleton: true, requiredVersion: '^19.0.0' },
          'react-dom': { singleton: true, requiredVersion: '^19.0.0' },
          // Same React Query instance as the host when remotes use federation scope;
          // separately mounted MFEs still receive the host QueryClient via runtime mount context.
          '@tanstack/react-query': {
            singleton: true,
            requiredVersion: '^5.90.0',
          },
        },
      }),
    ],
    resolve: {
      alias: [
        { find: '@', replacement: path.resolve(__dirname, './src-app') },
        // Every entry of use-sync-external-store (shim, with-selector, both)
        // is served by ESM on React 19's own hook. Bundled as CommonJS it
        // blanks the portal; see src-app/app/lib/syncExternalStore.ts.
        {
          find: /^use-sync-external-store(\/shim)?(\/index|\/with-selector)?(\.js)?$/,
          replacement: path.resolve(__dirname, './src-app/app/lib/syncExternalStore.ts'),
        },
        // CommonJS lodash does not tree-shake: two named imports in
        // @gears-frontx/studio pulled in the whole library. Bare `lodash`
        // only — `lodash/clamp` and the like stay what they are.
        { find: /^lodash$/, replacement: path.resolve(__dirname, './src-app/app/lib/lodash.ts') },
      ],
      dedupe: ['@gears-frontx/api', '@gears-frontx/framework', '@gears-frontx/react'],
    },
    optimizeDeps: {
      include: ['react', 'react-dom', 'react/jsx-runtime', '@globaltypesystem/gts-ts'],
    },
    build: {
      target: 'esnext',
      // No manualChunks: @module-federation/vite ignores them in a federated
      // build ("conflicts with module federation"), so the chunks are its own.
      // Increase chunk size warning limit or disable it
      chunkSizeWarningLimit: 500,
    },
  };
});
