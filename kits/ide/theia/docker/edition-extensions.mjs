// The Theia extensions an image's IDE leaves out of its build.
//
//   node edition-extensions.mjs <browser-app/package.json> <extension>...
//
// `theia build` generates the frontend and backend from the app's
// `dependencies`, each Theia extension with whatever it pulls in, so an
// extension taken off that list is gone from bundle.js and lib/backend
// together. The Glasshouse image does this for what its workbench never shows
// (kits/ide/theia/Dockerfile, stage `build-glasshouse`); the Studio image builds the
// list as it is.
//
// A name that is not a dependency fails the build: a renamed extension would
// otherwise come back into the image without anybody noticing.

import { readFileSync, writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

export function withoutExtensions(manifest, names) {
    const dependencies = { ...(manifest.dependencies ?? {}) };
    const missing = names.filter(name => !(name in dependencies));
    if (missing.length > 0) {
        throw new Error(`not a dependency of ${manifest.name ?? 'the app'}: ${missing.join(', ')}`);
    }
    for (const name of names) {
        delete dependencies[name];
    }
    return { ...manifest, dependencies };
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
    const [file, ...names] = process.argv.slice(2);
    if (!file || names.length === 0) {
        console.error('usage: node edition-extensions.mjs <package.json> <extension>...');
        process.exit(2);
    }
    const manifest = JSON.parse(readFileSync(file, 'utf8'));
    writeFileSync(file, `${JSON.stringify(withoutExtensions(manifest, names), null, 2)}\n`);
    console.log(`left out of ${file}: ${names.join(', ')}`);
}
