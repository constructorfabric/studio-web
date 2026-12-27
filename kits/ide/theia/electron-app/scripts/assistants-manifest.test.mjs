// node --test electron-app/scripts/assistants-manifest.test.mjs — no network.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { gearboxEngineUrl, gearboxEngineVersion, gearboxRef, metadataUrl, openVsxEntry, parseFetchVsixPins, shortLabel, studioCliUrl, studioCliVersion } from './assistants-manifest.mjs';

const theia = join(dirname(fileURLToPath(import.meta.url)), '..', '..');

test('reads the fetch_vsix pins of kits/ide/theia/Dockerfile, the one pin', () => {
    const pins = parseFetchVsixPins(readFileSync(join(theia, 'Dockerfile'), 'utf8'));
    assert.deepEqual(pins.map(p => p.dir), ['anthropic.claude-code', 'openai.chatgpt']);
    for (const pin of pins) {
        assert.match(pin.version, /^\d+\.\d+\.\d+$/);
        assert.equal(`${pin.namespace}.${pin.name}`.toLowerCase(), pin.dir);
    }
});

test('reads them from a CRLF checkout, skipping the function that defines fetch_vsix', () => {
    const text = [
        'RUN fetch_vsix() { \\',
        '      namespace="$1"; name="$2"; \\',
        '    }; \\',
        '    fetch_vsix Anthropic claude-code 2.1.227 anthropic.claude-code; \\',
        '    fetch_vsix openai chatgpt 26.5803.61601 openai.chatgpt',
    ].join('\r\n');
    assert.deepEqual(parseFetchVsixPins(text), [
        { namespace: 'Anthropic', name: 'claude-code', version: '2.1.227', dir: 'anthropic.claude-code' },
        { namespace: 'openai', name: 'chatgpt', version: '26.5803.61601', dir: 'openai.chatgpt' },
    ]);
});

test('asks open-vsx for one version, or for the newest', () => {
    assert.equal(metadataUrl('openai', 'chatgpt', 'win32-x64', '26.1.2'), 'https://open-vsx.org/api/openai/chatgpt/win32-x64/26.1.2');
    assert.equal(metadataUrl('openai', 'chatgpt', 'win32-x64'), 'https://open-vsx.org/api/openai/chatgpt/win32-x64');
});

test('labels an assistant by its name, not its tagline', () => {
    assert.equal(shortLabel('Codex – OpenAI’s coding agent', 'x'), 'Codex');
    assert.equal(shortLabel('Claude Code for VS Code', 'x'), 'Claude Code');
    assert.equal(shortLabel(undefined, 'openai.chatgpt'), 'openai.chatgpt');
});

test('writes an entry the app installs from open-vsx, with no version to pin', () => {
    assert.deepEqual(openVsxEntry('Anthropic.claude-code', 'Claude Code for VS Code'), {
        id: 'anthropic.claude-code', label: 'Claude Code', source: 'open-vsx',
    });
    assert.deepEqual(openVsxEntry('openai.chatgpt', undefined), { id: 'openai.chatgpt', label: 'openai.chatgpt', source: 'open-vsx' });
});

test('versions the Constructor Studio CLI by its pins, as build_vsix.py does', () => {
    const pin = JSON.parse(readFileSync(join(theia, 'cfs.json'), 'utf8'));
    const version = studioCliVersion(pin);
    assert.equal(version, `${pin.engine.replace(/^v/, '')}-${pin.ref.slice(0, 7)}.${pin.extension.build}`);
    // A version the desktop's manifest check accepts, and a folder name.
    assert.match(version, /^[0-9A-Za-z][0-9A-Za-z.+-]*$/);
    assert.equal(
        studioCliUrl('https://github.com/o/r/releases/download/', '1.6.2-ca55c66.1', 'win32-x64'),
        'https://github.com/o/r/releases/download/studio-cli-v1.6.2-ca55c66.1/constructorfabric.studio-cli-1.6.2-ca55c66.1-win32-x64.vsix'
    );
});

test('versions the gearbox engine by its packaging and the revision kits/ide/theia/Dockerfile pins, as build_vsix.py does', () => {
    const ref = gearboxRef(readFileSync(join(theia, 'Dockerfile'), 'utf8'));
    assert.match(ref, /^[0-9a-f]{40}$/);
    const packaging = JSON.parse(readFileSync(join(theia, 'gearbox-engine', 'package.json'), 'utf8')).version;
    assert.equal(gearboxEngineVersion(packaging, ref), `${packaging}-${ref.slice(0, 7)}`);
    assert.equal(gearboxRef('ARG STUDIO_GEARBOX_DESKTOP_REF=3b64969f4ed01558d6e0697edc5cd5477e041cef\r\nRUN x'), '3b64969f4ed01558d6e0697edc5cd5477e041cef');
    assert.equal(
        gearboxEngineUrl('https://github.com/o/r/releases/download/', '0.1.0-3b64969', 'win32-x64'),
        'https://github.com/o/r/releases/download/gearbox-engine-v0.1.0-3b64969/constructorfabric.gearbox-engine-0.1.0-3b64969-win32-x64.vsix'
    );
});
