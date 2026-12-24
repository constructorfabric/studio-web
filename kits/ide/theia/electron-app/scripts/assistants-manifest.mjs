#!/usr/bin/env node
// The assistants' manifest for a desktop installer (#480).
//
//   node electron-app/scripts/assistants-manifest.mjs --dockerfile Dockerfile \
//       [--target win32-x64] [--studio-cli <repository>/releases/download] \
//       [--gearbox-engine <repository>/releases/download] --out assistants.json
//
// `--studio-cli` adds the Constructor Studio CLI (kits/ide/theia/studio-cli), which the
// app fetches and deploys the same way: the version kits/ide/theia/cfs.json pins, from
// the release the studio-cli workflow publishes it in.
//
// Claude Code and Codex are not in the installer, and not pinned: the app
// installs the newest version open-vsx has on its first start, as the
// Extensions view would (studio/src/node/desktop-open-vsx.ts), and the member
// updates or removes them there. Their entries are `{ id, label, source:
// 'open-vsx' }`. Which ones are kits/ide/theia/Dockerfile's `fetch_vsix` lines, the
// extensions the browser session carries; the label is open-vsx's name.

import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { resolve as resolvePath } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

const OPEN_VSX = 'https://open-vsx.org/api';

/** `fetch_vsix <namespace> <name> <version> <dir>` lines, as the Dockerfile writes them. */
export function parseFetchVsixPins(dockerfile) {
    const pins = [];
    for (const raw of dockerfile.replace(/\r/g, '').split('\n')) {
        const match = /^\s*fetch_vsix\s+([^\s;\\]+)\s+([^\s;\\]+)\s+([^\s;\\]+)\s+([^\s;\\]+)/.exec(raw);
        if (match) {
            const [, namespace, name, version, dir] = match;
            pins.push({ namespace, name, version, dir });
        }
    }
    return pins;
}

/** open-vsx's metadata of one version for one target, or of the newest when `version` is absent. */
export function metadataUrl(namespace, name, target, version) {
    return [OPEN_VSX, ...[namespace, name, target, version].filter(Boolean).map(encodeURIComponent)].join('/');
}

/** The name a member reads: open-vsx's display name without its tagline. */
export function shortLabel(displayName, fallback) {
    const name = String(displayName ?? '').split(/\s[–—-]\s/)[0].replace(/\s+for\s+VS\s?Code$/i, '').trim();
    return name || fallback;
}

/** One manifest entry: installed from open-vsx at whatever version it has, named as open-vsx names it. */
export function openVsxEntry(id, displayName) {
    return { id: id.toLowerCase(), label: shortLabel(displayName, id.toLowerCase()), source: 'open-vsx' };
}

async function getJson(url) {
    const response = await fetch(url);
    if (!response.ok) {
        const error = new Error(`${url} answered ${response.status}`);
        error.status = response.status;
        throw error;
    }
    return response.json();
}

export const STUDIO_CLI_ID = 'constructorfabric.studio-cli';

/** The Constructor Studio CLI extension's version: studio-cli/build_vsix.py's `extension_version`. */
export function studioCliVersion(pin) {
    return `${String(pin.engine).replace(/^v/, '')}-${String(pin.ref).slice(0, 7)}.${pin.extension.build}`;
}

/** Where the studio-cli workflow publishes one target's VSIX: a release per version. */
export function studioCliUrl(releases, version, target) {
    return `${releases.replace(/\/+$/, '')}/studio-cli-v${version}/${STUDIO_CLI_ID}-${version}-${target}.vsix`;
}

/**
 * The Constructor Studio CLI (kits/ide/theia/studio-cli), at the version kits/ide/theia/cfs.json
 * pins, from `releases` (a repository's `…/releases/download`). A release the
 * studio-cli workflow has not published yet is a warning: the build goes on
 * without it, and its IDE reaches `cfs` only where the member installed one.
 */
async function studioCliEntry(cfsJson, releases, target) {
    const version = studioCliVersion(JSON.parse(readFileSync(cfsJson, 'utf8')));
    return releaseEntry(STUDIO_CLI_ID, 'Constructor Studio CLI', version, target, studioCliUrl(releases, version, target), 'studio-cli');
}

export const GEARBOX_ENGINE_ID = 'constructorfabric.gearbox-engine';

/** The desktop engine's pinned revision, as kits/ide/theia/Dockerfile's gearbox stage names it (ADR-0075). */
export function gearboxRef(dockerfile) {
    return /^ARG STUDIO_GEARBOX_DESKTOP_REF=([0-9a-f]{7,40})\s*$/m.exec(dockerfile.replace(/\r/g, ''))?.[1];
}

/** The engine extension's version: gearbox-engine/build_vsix.py's `engine_version`. */
export function gearboxEngineVersion(packageVersion, ref) {
    return `${packageVersion}-${ref.slice(0, 7)}`;
}

/** Where the gearbox-engine workflow publishes one target's VSIX: a release per version. */
export function gearboxEngineUrl(releases, version, target) {
    return `${releases.replace(/\/+$/, '')}/gearbox-engine-v${version}/${GEARBOX_ENGINE_ID}-${version}-${target}.vsix`;
}

/**
 * The gearbox engine (kits/ide/theia/gearbox-engine), at the revision kits/ide/theia/Dockerfile
 * pins, from `releases`. A release the gearbox-engine workflow has not
 * published yet is a warning: the build goes on without it, and its gear
 * catalogue says no engine is installed.
 */
async function gearboxEngineEntry(dockerfile, packageJson, releases, target) {
    const ref = gearboxRef(readFileSync(dockerfile, 'utf8'));
    if (!ref) {
        throw new Error(`${dockerfile} no longer pins the desktop's gearbox engine as ARG STUDIO_GEARBOX_DESKTOP_REF`);
    }
    const version = gearboxEngineVersion(JSON.parse(readFileSync(packageJson, 'utf8')).version, ref);
    return releaseEntry(GEARBOX_ENGINE_ID, 'Gearbox engine', version, target, gearboxEngineUrl(releases, version, target), 'gearbox-engine');
}

/** A VSIX the app fetches from a release: pinned by the digest of what this build downloaded. */
async function releaseEntry(id, label, version, target, url, workflow) {
    const response = await fetch(url);
    if (!response.ok) {
        console.log(`::warning::${url} answered ${response.status}: this build ships no ${label} (run the ${workflow} workflow)`);
        return undefined;
    }
    const bytes = Buffer.from(await response.arrayBuffer());
    const sha256 = createHash('sha256').update(bytes).digest('hex');
    console.log(`${id} ${version} (${target}): ${(bytes.length / 1048576).toFixed(0)} MB, sha256 ${sha256}`);
    return { id, label, version, target, url, sha256 };
}

async function main() {
    const { values } = parseArgs({
        options: {
            dockerfile: { type: 'string' },
            target: { type: 'string', default: 'win32-x64' },
            out: { type: 'string' },
            // `<repository>/releases/download`, where the studio-cli workflow
            // publishes the CLI extension; the version comes from cfs.json.
            'studio-cli': { type: 'string' },
            'cfs-json': { type: 'string' },
            // The same, for the gearbox engine (gearbox-engine workflow); the
            // revision comes from the Dockerfile.
            'gearbox-engine': { type: 'string' },
        },
    });
    if (!values.dockerfile || !values.out) {
        console.error('usage: assistants-manifest.mjs --dockerfile <kits/ide/theia/Dockerfile> [--target win32-x64] --out <assistants.json>');
        process.exit(2);
    }
    const pins = parseFetchVsixPins(readFileSync(values.dockerfile, 'utf8'));
    if (pins.length === 0) {
        console.error(`::error::${values.dockerfile} no longer names the assistant extensions the way this script reads them (fetch_vsix)`);
        process.exit(1);
    }
    const assistants = [];
    for (const pin of pins) {
        // The label only: a missing name is the id, not a failed build.
        let displayName;
        try {
            displayName = (await getJson(metadataUrl(pin.namespace, pin.name, values.target))).displayName;
        } catch (error) {
            console.log(`::warning::${pin.dir}: open-vsx did not answer (${error.message}); labelled by its id`);
        }
        const entry = openVsxEntry(pin.dir, displayName);
        console.log(`${entry.id} (${entry.label}): the newest from open-vsx, on first start`);
        assistants.push(entry);
    }
    if (values['studio-cli']) {
        const cfsJson = values['cfs-json'] ?? resolvePath(values.dockerfile, '..', 'cfs.json');
        const cli = await studioCliEntry(cfsJson, values['studio-cli'], values.target);
        if (cli) {
            assistants.push(cli);
        }
    }
    if (values['gearbox-engine']) {
        const packageJson = resolvePath(values.dockerfile, '..', 'gearbox-engine', 'package.json');
        const engine = await gearboxEngineEntry(values.dockerfile, packageJson, values['gearbox-engine'], values.target);
        if (engine) {
            assistants.push(engine);
        }
    }
    writeFileSync(values.out, `${JSON.stringify({ assistants }, null, 2)}\n`);
    console.log(`wrote ${values.out}`);
}

if (process.argv[1] && fileURLToPath(import.meta.url) === resolvePath(process.argv[1])) {
    main().catch(error => {
        console.error(`::error::${error.message}`);
        process.exit(1);
    });
}
