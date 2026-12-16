// The shell SDK as packages on GitHub Packages (#1155): the manifest a
// package is published with (kit-sdk-pack.mjs --publish-as) and how a kit's
// package.json names a published SDK (kit-template-sync.mjs).
//
//   node --test scripts/kit-sdk.test.mjs

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

import { aliasSpec, publishedManifest, publishedName, SHARED_MODULES, SHARED_RANGES } from './kit-sdk-pack.mjs';

const here = dirname(fileURLToPath(import.meta.url));

test('an SDK package is published under the scope, by its Studio name', () => {
  assert.equal(publishedName('@constructorfabric', '@constructor-studio/mfe-shared'), '@constructorfabric/studio-mfe-shared');
  assert.equal(
    publishedName('@constructorfabric', '@gears-frontx/frontx-template-shell'),
    '@constructorfabric/studio-frontx-template-shell',
  );
  assert.equal(publishedName('@constructorfabric', '@constructor-studio/shell-sdk'), '@constructorfabric/studio-shell-sdk');
  assert.throws(() => publishedName('@constructorfabric', 'react'), /not an SDK package/);
  assert.equal(
    aliasSpec('@constructorfabric', '@constructor-studio/mfe-shared', '0.3.0'),
    'npm:@constructorfabric/studio-mfe-shared@0.3.0',
  );
});

test('the published manifest is public, versioned, pointed at GitHub Packages and has no workspace ties', () => {
  const manifest = {
    name: '@constructor-studio/mfe-shared',
    private: true,
    version: '0.1.0',
    workspaces: ['x/*'],
    overrides: { '@gears-frontx/frontx-template-shell': 'file:.' },
    exports: { '.': './src/index.ts' },
    dependencies: { react: '19.2.4', '@gears-frontx/frontx-template-shell': '0.1.0-alpha.2' },
  };
  const published = publishedManifest(manifest, {
    scope: '@constructorfabric',
    version: '0.3.0',
    directory: 'studio-frontend/src-app/mfe_packages/shared',
  });
  assert.equal(published.name, '@constructorfabric/studio-mfe-shared');
  assert.equal(published.version, '0.3.0');
  assert.equal(published.private, undefined);
  assert.equal(published.workspaces, undefined);
  assert.equal(published.overrides, undefined);
  assert.deepEqual(published.publishConfig, { registry: 'https://npm.pkg.github.com' });
  assert.equal(published.repository.directory, 'studio-frontend/src-app/mfe_packages/shared');
  assert.match(published.repository.url, /github\.com\/constructorfabric\/studio-web/);
  assert.deepEqual(published.exports, manifest.exports);
  // The other SDK package by its alias, at the same SDK version.
  assert.equal(
    published.dependencies['@gears-frontx/frontx-template-shell'],
    'npm:@constructorfabric/studio-frontx-template-shell@0.3.0',
  );
  assert.equal(published.dependencies.react, '19.2.4');
  // The source manifest is not touched.
  assert.equal(manifest.private, true);
});

function kitWith(sdk, packageJson, npmrc) {
  const dir = mkdtempSync(join(tmpdir(), 'kit-sdk-test-'));
  mkdirSync(join(dir, 'mfe'));
  mkdirSync(join(dir, 'sdk'));
  writeFileSync(join(dir, 'sdk', 'kit-sdk.json'), JSON.stringify(sdk));
  writeFileSync(join(dir, 'mfe', 'package.json'), JSON.stringify(packageJson));
  if (npmrc !== undefined) writeFileSync(join(dir, 'mfe', '.npmrc'), npmrc);
  return dir;
}

function sync(dir, extra = []) {
  execFileSync(process.execPath, [join(here, 'kit-template-sync.mjs'), '--sdk', join(dir, 'sdk', 'kit-sdk.json'), '--dir', dir, ...extra], {
    encoding: 'utf8',
  });
  return JSON.parse(readFileSync(join(dir, 'mfe', 'package.json'), 'utf8'));
}

const PUBLISHED_SDK = {
  kit_api: 1,
  shared: { react: '19.2.4', '@gears-frontx/mfes': '0.4.0' },
  build: { '@gears-frontx/frontx-template-shell': '0.1.0-alpha.2', vite: '6.4.3' },
  mfe_shared: '0.3.0',
  shell_sdk: '0.3.0',
  studio_version: '0.1.0',
  studio_range: '^0.1',
  sdk_version: '0.3.0',
  registry: {
    '@constructor-studio/mfe-shared': 'npm:@constructorfabric/studio-mfe-shared@0.3.0',
    '@constructor-studio/shell-sdk': 'npm:@constructorfabric/studio-shell-sdk@0.3.0',
    '@gears-frontx/frontx-template-shell': 'npm:@constructorfabric/studio-frontx-template-shell@0.3.0',
  },
  mfe_shared_dependencies: { react: '19.2.4', '@gears-frontx/ui-kit': '0.4.10', 'lucide-react': '0.563.0' },
};

test('a published SDK is named by npm aliases, and the kit gets the registry lines', () => {
  const dir = kitWith(PUBLISHED_SDK, {
    name: '@acme/my-kit-mfe',
    dependencies: {
      '@constructor-studio/mfe-shared': 'file:../sdk/constructor-studio-mfe-shared-0.1.0.tgz',
      '@gears-frontx/ui-kit': '0.4.9',
      react: '19.0.0',
    },
    devDependencies: { '@gears-frontx/frontx-template-shell': 'file:../sdk/x.tgz' },
  });
  try {
    const manifest = sync(dir);
    assert.equal(manifest.dependencies['@constructor-studio/mfe-shared'], 'npm:@constructorfabric/studio-mfe-shared@0.3.0');
    assert.equal(
      manifest.devDependencies['@gears-frontx/frontx-template-shell'],
      'npm:@constructorfabric/studio-frontx-template-shell@0.3.0',
    );
    assert.equal(manifest.dependencies.react, '19.2.4');
    assert.equal(manifest.dependencies['@gears-frontx/mfes'], '0.4.0');
    // mfe-shared's own dependency the kit lists: aligned from kit-sdk.json.
    assert.equal(manifest.dependencies['@gears-frontx/ui-kit'], '0.4.10');
    // One it does not list stays out.
    assert.equal(manifest.dependencies['lucide-react'], undefined);
    assert.equal(manifest.devDependencies.vite, '6.4.3');
    assert.equal(manifest.devDependencies['@constructor-studio/shell-sdk'], 'npm:@constructorfabric/studio-shell-sdk@0.3.0');
    const npmrc = readFileSync(join(dir, 'mfe', '.npmrc'), 'utf8').split('\n');
    assert.ok(npmrc.includes('@constructorfabric:registry=https://npm.pkg.github.com'));
    assert.ok(npmrc.includes('//npm.pkg.github.com/:_authToken=${NODE_AUTH_TOKEN}'));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('an existing .npmrc keeps its lines and gains only the missing ones, once', () => {
  const dir = kitWith(PUBLISHED_SDK, { name: 'k', dependencies: {} }, 'save-exact=true\n@constructorfabric:registry=https://npm.pkg.github.com\n');
  try {
    sync(dir);
    sync(dir);
    const lines = readFileSync(join(dir, 'mfe', '.npmrc'), 'utf8').split('\n').filter(Boolean);
    assert.deepEqual(lines, [
      'save-exact=true',
      '@constructorfabric:registry=https://npm.pkg.github.com',
      '//npm.pkg.github.com/:_authToken=${NODE_AUTH_TOKEN}',
    ]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('--tarballs over a published SDK names the published tarballs, and writes no .npmrc', () => {
  const dir = kitWith(PUBLISHED_SDK, { name: 'k', dependencies: {} });
  try {
    const manifest = sync(dir, ['--tarballs', 'https://example.invalid/sdk/']);
    assert.equal(
      manifest.dependencies['@constructor-studio/mfe-shared'],
      'https://example.invalid/sdk/constructorfabric-studio-mfe-shared-0.3.0.tgz',
    );
    assert.equal(
      manifest.devDependencies['@gears-frontx/frontx-template-shell'],
      'https://example.invalid/sdk/constructorfabric-studio-frontx-template-shell-0.3.0.tgz',
    );
    assert.throws(() => readFileSync(join(dir, 'mfe', '.npmrc')));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('an SDK packed for file use still names its local tarballs', () => {
  const { registry, sdk_version, mfe_shared_dependencies, ...local } = PUBLISHED_SDK;
  const dir = kitWith({ ...local, mfe_shared: '0.1.0' }, { name: 'k', dependencies: {} });
  try {
    const manifest = sync(dir);
    assert.equal(manifest.dependencies['@constructor-studio/mfe-shared'], 'file:../sdk/constructor-studio-mfe-shared-0.1.0.tgz');
    assert.equal(
      manifest.devDependencies['@gears-frontx/frontx-template-shell'],
      'file:../sdk/gears-frontx-frontx-template-shell-0.1.0-alpha.2.tgz',
    );
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('the shared modules are the shell SDK contract, each with a range', () => {
  assert.ok(SHARED_MODULES.includes('react'));
  assert.deepEqual(Object.keys(SHARED_RANGES), SHARED_MODULES);
});

test("a kit.json without a studio range gets the SDK's line; one it has stays", () => {
  const dir = kitWith(PUBLISHED_SDK, { name: 'k', dependencies: {} });
  try {
    writeFileSync(join(dir, 'kit.json'), JSON.stringify({ slug: 'k', name: 'K' }));
    sync(dir);
    assert.equal(JSON.parse(readFileSync(join(dir, 'kit.json'), 'utf8')).studio, '^0.1');
    writeFileSync(join(dir, 'kit.json'), JSON.stringify({ slug: 'k', name: 'K', studio: '>=0.1.0, <0.3.0' }));
    sync(dir);
    assert.equal(JSON.parse(readFileSync(join(dir, 'kit.json'), 'utf8')).studio, '>=0.1.0, <0.3.0');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('an SDK packed before the shell-sdk package names none', () => {
  const { registry, ...rest } = PUBLISHED_SDK;
  const { ['@constructor-studio/shell-sdk']: _gone, ...older } = registry;
  const dir = kitWith({ ...rest, shell_sdk: undefined, registry: older }, { name: 'k', dependencies: {} });
  try {
    const manifest = sync(dir);
    assert.equal(manifest.devDependencies['@constructor-studio/shell-sdk'], undefined);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
