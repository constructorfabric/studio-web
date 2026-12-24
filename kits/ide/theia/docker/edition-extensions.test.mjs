// What the Glasshouse image's build does to the IDE's extension list
// (edition-extensions.mjs): takes the named ones off, keeps every other
// dependency and field, and refuses a name that is not there.

import assert from 'node:assert/strict';
import { mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import { withoutExtensions } from './edition-extensions.mjs';

const script = join(dirname(fileURLToPath(import.meta.url)), 'edition-extensions.mjs');
const app = {
    name: 'browser-app',
    dependencies: { '@theia/core': '1.75.0', 'drawio-editor': '0.0.0', 'gearbox-studio': '0.1.0', studio: '0.0.0' },
    theia: { target: 'browser' },
};

test('takes the named extensions off and keeps the rest', () => {
    const left = withoutExtensions(app, ['drawio-editor', 'gearbox-studio']);
    assert.deepEqual(left.dependencies, { '@theia/core': '1.75.0', studio: '0.0.0' });
    assert.deepEqual(left.theia, app.theia);
    assert.ok('drawio-editor' in app.dependencies, 'the manifest handed in is not changed');
});

test('refuses a name the app does not depend on', () => {
    assert.throws(() => withoutExtensions(app, ['gearbox-studio', 'gearbox']), /not a dependency of browser-app: gearbox$/);
});

test('rewrites the package.json it is given', async () => {
    const file = join(await mkdtemp(join(tmpdir(), 'edition-extensions-')), 'package.json');
    await writeFile(file, JSON.stringify(app));
    const run = spawnSync(process.execPath, [script, file, 'drawio-editor'], { encoding: 'utf8' });
    assert.equal(run.status, 0, run.stderr);
    const written = JSON.parse(await readFile(file, 'utf8'));
    assert.deepEqual(Object.keys(written.dependencies), ['@theia/core', 'gearbox-studio', 'studio']);

    const refused = spawnSync(process.execPath, [script, file, 'drawio-editor'], { encoding: 'utf8' });
    assert.notEqual(refused.status, 0);
});
