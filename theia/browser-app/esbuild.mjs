/**
 * This file can be edited to adjust the ESBuild build process.
 * To reset, delete this file and rerun theia build again.
 *
 * NB it lives HERE and not at the repository root. `build:browser` runs
 * `npm --prefix browser-app run bundle`, so `theia build` executes with this
 * directory as its working directory and reads this file; the root-level
 * esbuild.mjs/gen-esbuild.*.mjs are leftovers from the flat fabric-poc layout
 * and are not consulted. `.gitignore` ignores `*-app/*`, so this file is
 * exempted there explicitly — without that it would vanish from a fresh
 * checkout and the image would silently build without the two corrections
 * below.
 */
import { browserOptions, watch, minify, sourcemap, compression } from './gen-esbuild.browser.mjs';
import { nodeOptions } from './gen-esbuild.node.mjs';

import { compressAssetsPlugin } from '@theia/bundle-plugin';
import esbuild from 'esbuild';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const shims = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', 'esbuild-shims');

/*
 * Mermaid and KaTeX are emitted after the main build, whose compression pass
 * (`compressAssetsPlugin`, gzip copies the backend serves to a browser that
 * accepts them) had already run: mermaid.js went out as 3.4 MB uncompressed
 * on the first diagram. Each gets its own pass now.
 */
const compressed = [compressAssetsPlugin({ compress: compression })];

/*
 * Mermaid as its own script.
 *
 * Measured 2026-08-14: mermaid, @mermaid-js/parser, cytoscape, katex and
 * layout-base accounted for 2.9 MB — 16% — of the initial bundle, even though
 * mermaid-view.js only ever reaches them through `import('mermaid')`. esbuild
 * splits a dynamic import only when the output is ESM and `splitting` is on;
 * this build is an IIFE, so the import was inlined. Making the whole
 * application ESM to fix that would also make the Monaco and plugin-host
 * workers ESM, which they are not, so mermaid gets its own entry point
 * instead and mermaid-view.js loads it with a script tag on first use.
 *
 * The entry point sits one level up because it is shared with the electron
 * build and is tracked normally there; `*-app/*` would otherwise hide it.
 */
const mermaidOptions = {
    entryPoints: { mermaid: '../mermaid-entry.mjs' },
    bundle: true,
    format: 'iife',
    globalName: 'studioMermaid',
    outdir: 'lib/frontend',
    platform: 'browser',
    mainFields: ['browser', 'module', 'main'],
    loader: browserOptions.loader,
    minify,
    sourcemap,
    plugins: compressed
};

/*
 * KaTeX as its own script, for the same reason as mermaid above and with one
 * addition of its own.
 *
 * Math is a document construct, not an application one: a project can go a
 * whole session without opening a file that contains an equation. So the
 * renderer and its stylesheet load on the first math node and never otherwise.
 *
 * THE FONTS ARE FILES, NOT DATA URLS, and that is the addition. KaTeX's
 * stylesheet declares twenty font faces in three formats each; with the
 * generated `.woff2: dataurl` loader they base64 into the CSS and it measures
 * 1.46 MB, all of it fetched to render one fraction. As files it measures
 * 23 KB and the browser fetches only the two or three faces an equation
 * actually uses. Same correction, same reasoning, as `.wasm: file` below.
 */
const katexOptions = {
    entryPoints: { katex: '../katex-entry.mjs' },
    bundle: true,
    format: 'iife',
    globalName: 'studioKatex',
    outdir: 'lib/frontend',
    assetNames: '[name]',
    platform: 'browser',
    mainFields: ['browser', 'module', 'main'],
    loader: { ...browserOptions.loader, '.woff2': 'file', '.woff': 'file', '.ttf': 'file' },
    minify,
    sourcemap,
    plugins: compressed
};

/*
 * Two libraries a dependency inlines whole into bundle.js, answered smaller
 * (measured on the Test image 2026-12-02, bundle.js 26.2 MB):
 *
 * - `mermaid`: @theia/ai-chat-ui's own copy, ~1.9 MB with its parser,
 *   cytoscape, katex and dagre, for diagrams in chat answers. The shim hands it
 *   the mermaid.js script above on first use (esbuild-shims/mermaid-script.cjs).
 * - `date-fns/locale`: every locale date-fns ships, ~1 MB, for the chat's
 *   "2 hours ago"; the shim keeps the ones its lookup can match.
 *
 * Only the main browser build: the mermaid entry above must bundle the real one.
 */
const sharedLibraryShims = {
    name: 'studio-shared-library-shims',
    setup(build) {
        build.onResolve({ filter: /^mermaid$/ }, () => ({ path: path.join(shims, 'mermaid-script.cjs') }));
        build.onResolve({ filter: /^date-fns\/locale$/ }, () => ({ path: path.join(shims, 'date-fns-locales.mjs') }));
    }
};

/*
 * Two corrections to the generated browser options.
 *
 * `.wasm` as a data URL: vscode-oniguruma's 616 KB grammar engine was being
 * base64-encoded into bundle.js and inflated by a third on the way in, then
 * parsed as part of the main script on every cold load. Theia's own code
 * already expects a URL there — createOnigasmLib does `fetch(onigasmPath)`
 * and its comment says "Webpack's wasm loader should give us a URL" — so the
 * `file` loader is what that call was written for. The browser fetches it in
 * parallel and caches it.
 *
 * `secondary-window`: an 11.59 MB second copy of the application, built for
 * Theia's "move this view to a separate window" feature. The product shell
 * suppresses the chrome that offers it, so nothing opens it, and it is 13.9 MB
 * of every image. Dropping the entry point is reversible in one line if the
 * feature is ever surfaced.
 */
const { 'secondary-window': _droppedSecondaryWindow, ...keptEntryPoints } = browserOptions.entryPoints;
const correctedBrowserOptions = {
    ...browserOptions,
    entryPoints: keptEntryPoints,
    loader: { ...browserOptions.loader, '.wasm': 'file' },
    // First, so these answer before the generated resolvers; compression stays last.
    plugins: [sharedLibraryShims, ...browserOptions.plugins]
};

const browserContext = await esbuild.context(correctedBrowserOptions);
const nodeContext = await esbuild.context(nodeOptions);
const mermaidContext = await esbuild.context(mermaidOptions);
const katexContext = await esbuild.context(katexOptions);

if (watch) {
    await Promise.all([
        browserContext.watch(),
        nodeContext.watch(),
        mermaidContext.watch(),
        katexContext.watch(),
    ]);
} else {
    try {
        await browserContext.rebuild();
        await browserContext.dispose();
        await nodeContext.rebuild();
        await nodeContext.dispose();
        await mermaidContext.rebuild();
        await mermaidContext.dispose();
        await katexContext.rebuild();
        await katexContext.dispose();
    } catch {
        process.exit(1);
    }
}
