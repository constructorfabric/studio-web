/*
 * `require('mermaid')` in the IDE's main bundle, answered by the `mermaid.js`
 * script the build already emits (`mermaid-entry.mjs`, global `studioMermaid`).
 *
 * @theia/ai-chat-ui renders diagrams in chat answers and loads its own copy of
 * mermaid "lazily", as `Promise.resolve().then(() => require('mermaid'))`. The
 * browser bundle is an IIFE, so esbuild inlines that copy anyway: measured
 * 2026-12-02 on the Test image, about 1.9 MB of bundle.js (mermaid with
 * @mermaid-js/parser, cytoscape, katex, dagre) that every IDE start parsed for
 * a diagram a chat seldom draws, beside the very same library in mermaid.js.
 *
 * The caller awaits what `require` returns and reads `.default` from it, so
 * this module IS that promise: evaluated on the first require only (esbuild
 * wraps CommonJS lazily), it adds the script tag then and resolves to
 * `{ default: mermaid }`. Product-ext's mermaid-view.js loads the same script
 * the same way, so the two share one instance; both initialise it with
 * `securityLevel: 'strict'` before each render.
 */
'use strict';

const MERMAID_SCRIPT = 'mermaid.js';
const MERMAID_GLOBAL = 'studioMermaid';

function loaded() {
    const global = globalThis[MERMAID_GLOBAL];
    return global ? { default: global.default || global } : undefined;
}

module.exports = new Promise((resolve, reject) => {
    const existing = loaded();
    if (existing) {
        resolve(existing);
        return;
    }
    const script = document.createElement('script');
    script.src = new URL(MERMAID_SCRIPT, document.baseURI).toString();
    script.async = true;
    script.onload = () => {
        const module = loaded();
        if (module) {
            resolve(module);
        } else {
            reject(new Error('mermaid.js loaded but exposed no global'));
        }
    };
    script.onerror = () => reject(new Error('could not load mermaid.js'));
    document.head.appendChild(script);
});
