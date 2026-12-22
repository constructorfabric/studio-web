import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { screenDomain } from '@gears-frontx/react';
import {
  EDITOR_TAB,
  STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL,
  STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL_LEGACY,
  projectTabRoute,
} from '@constructor-studio/mfe-shared';
import { listMfePackages } from '../../../scripts/lib/kits-layout.mjs';
import { withLegacyEditorClaims, type MfeManifestConfig } from '@/app/mfe/bootstrap';
import type { StudioScreenExtension } from '@/app/mfe/screenLevels';
import { availableScreens, shellTabs } from './AvailableScreens';

function screen(route: string, kit?: string, more: Record<string, unknown> = {}): StudioScreenExtension {
  return {
    id: `ext${route}`,
    domain: 'screen',
    entry: 'entry',
    presentation: { label: route, route, ...(kit ? { kit } : {}), ...more },
  } as unknown as StudioScreenExtension;
}

const screens = [
  screen('/organization/overview'),
  screen('/issues', 'project-issues'),
  screen('/releases', 'product-releases'),
];

describe('availableScreens', () => {
  it("lists the shell's screens and a kit's only where its kit is installed", () => {
    const { tabs: _tabs, ...rest } = availableScreens(screens, new Set(['project-issues']));
    expect(rest).toEqual({
      routes: ['/issues', '/organization/overview'],
      kits: ['project-issues'],
      types: null,
    });
  });

  it('hides nothing while the installed kits are unknown', () => {
    const { tabs: _tabs, ...rest } = availableScreens(screens, null);
    expect(rest).toEqual({
      routes: ['/issues', '/organization/overview', '/releases'],
      kits: null,
      types: null,
    });
  });

  it('publishes which declared types are installed, by GTS id (ADR-0071 §5)', () => {
    const PR = 'gts.cf.studio.domain.pull_request.v1~';
    const MS = 'gts.cf.studio.domain.milestone.v1~';
    const withNeeds = [
      screen('/tests', 'project-tests', { sectionNeeds: [PR] }),
      screen('/projects/timeline', 'project-lifecycle', { needs: [MS] }),
    ];
    const known = availableScreens(withNeeds, new Set(['project-tests', 'project-lifecycle']), new Set([MS]));
    // Only what a screen declares, and only what is installed.
    expect(known.types).toEqual([MS]);
    // A section need never hides its screen; a screen need does.
    expect(known.routes).toEqual(['/projects/timeline', '/tests']);
    const none = availableScreens(withNeeds, new Set(['project-tests', 'project-lifecycle']), new Set());
    expect(none.routes).toEqual(['/tests']);
    expect(none.types).toEqual([]);
  });

  it('refuses a screen that asks for Construct Browser only where this browser may not open it', () => {
    const withEditor = [...screens, screen('/editor', 'some-editor', { requiresBrowser: 'construct' })];
    expect(availableScreens(withEditor, null).refused).toBeUndefined();
    const refused = availableScreens(withEditor, null, null, true);
    // The editor still shows: refused names why it cannot be opened from here.
    expect(refused.routes).toContain('/editor');
    expect(refused.refused).toEqual({ '/editor': 'construct_browser' });
    // A screen that asks for nothing is never refused, nor one that does not show.
    expect(availableScreens(screens, null, null, true).refused).toBeUndefined();
    expect(availableScreens(withEditor, new Set(), null, true).refused).toBeUndefined();
  });

  it("lists every level's tabs, installed or not, for a kit's page", () => {
    const tabs = availableScreens(screens, new Set()).tabs ?? [];
    expect(tabs.map((tab) => tab.route).sort()).toEqual(['/issues', '/organization/overview', '/releases']);
    expect(tabs.find((tab) => tab.route === '/issues')).toMatchObject({ kit: 'project-issues', modelTab: 'issues' });
  });
});

describe('shellTabs', () => {
  it("orders by level, main before settings, then order; leaves out what is not a tab", () => {
    const tabs = shellTabs([
      screen('/projects/settings', undefined, { level: 'project', placement: 'settings', order: 1 }),
      screen('/tests', 'project-tests', { level: 'project', order: 40, icon: 'lucide:flask-conical' }),
      screen('/projects/overview', undefined, { level: 'project', order: 10 }),
      screen('/space', undefined, { level: 'project', placement: 'hidden' }),
      screen('/kits', undefined, { level: 'platform', order: 10 }),
    ]);
    expect(tabs.map((tab) => tab.route)).toEqual(['/kits', '/projects/overview', '/tests', '/projects/settings']);
    expect(tabs[2]).toEqual({
      level: 'project',
      route: '/tests',
      label: '/tests',
      icon: 'lucide:flask-conical',
      placement: 'main',
      order: 40,
      kit: 'project-tests',
      modelTab: 'tests',
      entry: 'entry',
    });
  });

  it('carries the moments a kit claims its tab for, known ones only, and nothing on a tab that claims none', () => {
    const tabs = shellTabs([
      screen('/projects/artifacts', 'project-git', { level: 'project', order: 20, landing: ['first-import', 'uploads'] }),
      screen('/projects/odd', 'some-kit', { level: 'project', order: 30, landing: ['somewhere', 7] }),
      screen('/projects/overview', undefined, { level: 'project', order: 10 }),
    ]);
    expect(tabs.map((tab) => [tab.route, tab.landing])).toEqual([
      ['/projects/overview', undefined],
      ['/projects/artifacts', ['first-import', 'uploads']],
      ['/projects/odd', undefined],
    ]);
    expect('landing' in tabs[0]).toBe(false);
  });

  it('carries the names a kit claims its tab holds, well-formed ones only, and nothing on a tab that claims none', () => {
    const tabs = shellTabs([
      screen('/questions', 'graph-kit', { level: 'project', order: 20, holds: ['findings'] }),
      screen('/odd', 'some-kit', { level: 'project', order: 30, holds: ['Not A Name', 7] }),
      screen('/projects/overview', undefined, { level: 'project', order: 10 }),
    ]);
    expect(tabs.map((tab) => [tab.route, tab.holds])).toEqual([
      ['/projects/overview', undefined],
      ['/questions', ['findings']],
      ['/odd', undefined],
    ]);
    expect('holds' in tabs[0]).toBe(false);
  });
});

/** Every MFE package's manifest in this repository, the core's and the kits', as the shell registers it. */
function realManifests(): MfeManifestConfig[] {
  const frontendRoot = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../..');
  return listMfePackages(frontendRoot).flatMap((pkg) => {
    const file = path.join(pkg.dir, 'mfe.json');
    if (!fs.existsSync(file)) return [];
    const manifest = JSON.parse(fs.readFileSync(file, 'utf8')) as Partial<MfeManifestConfig>;
    return [{ entries: manifest.entries ?? [], extensions: manifest.extensions ?? [] }];
  });
}

const tabsOf = (configs: readonly MfeManifestConfig[]) =>
  shellTabs(
    configs
      .map(withLegacyEditorClaims)
      .flatMap((config) => config.extensions ?? [])
      .filter((extension) => extension.domain === screenDomain.id) as unknown as StudioScreenExtension[]
  );

describe("the project tab a project's status names, from the kits' own manifests", () => {
  const manifests = realManifests();
  const tabs = tabsOf(manifests);

  it('answers every tab, stage and step name the status and the Overview use', () => {
    const answers = Object.fromEntries(
      ['sources', 'specs', 'model', 'issues', 'components', 'product', 'releases', 'activity', 'ide', EDITOR_TAB].map((name) => [
        name,
        projectTabRoute(tabs, name),
      ])
    );
    expect(answers).toEqual({
      sources: '/projects/sources',
      specs: '/projects/specs',
      model: '/domain-model',
      issues: '/issues',
      components: '/product',
      product: '/product',
      releases: '/releases',
      activity: '/projects/activity',
      ide: '/space',
      [EDITOR_TAB]: '/space',
    });
  });

  it('opens findings on the tab that claims them, not on the tab the signal names', () => {
    expect(projectTabRoute(tabs, 'model', 'findings')).toBe('/issues');
    expect(projectTabRoute(tabs, 'model')).toBe('/domain-model');
  });

  it('keeps Open IDE for an IDE bundle built before its tab claimed a name and the frame property was renamed', () => {
    const older = manifests.map((config) => {
      const editor = config.entries.some(
        (entry) => (entry as { urlProperty?: string }).urlProperty === STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL
      );
      if (!editor) return config;
      return {
        entries: config.entries.map((entry) => ({
          ...entry,
          requiredProperties: [STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL_LEGACY],
          urlProperty: STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL_LEGACY,
        })),
        extensions: (config.extensions ?? []).map((extension) => {
          const { holds: _holds, ...presentation } = (extension as unknown as { presentation: Record<string, unknown> })
            .presentation;
          return { ...extension, presentation } as typeof extension;
        }),
      } as MfeManifestConfig;
    });
    expect(projectTabRoute(tabsOf(older), 'ide')).toBe('/space');
    expect(projectTabRoute(tabsOf(older), EDITOR_TAB)).toBe('/space');
    // Without the shell's reading, such a bundle's tab answers nothing for it.
    const unread = shellTabs(
      older.flatMap((config) => config.extensions ?? []).filter((e) => e.domain === screenDomain.id) as unknown as StudioScreenExtension[]
    );
    expect(projectTabRoute(unread, 'ide')).toBeNull();
  });
});

describe('withLegacyEditorClaims', () => {
  const frame = (urlProperty: string) => ({
    id: 'entry.editor',
    requiredProperties: [urlProperty],
    actions: [],
    domainActions: [],
    urlProperty,
    publicPath: '/mfes/editor/',
  });
  const tab = (presentation: Record<string, unknown>, domain = screenDomain.id) =>
    ({ id: 'ext.editor', domain, entry: 'entry.editor', presentation: { label: 'Editor', route: '/editor', ...presentation } }) as never;
  const presentationOf = (config: MfeManifestConfig) =>
    (withLegacyEditorClaims(config).extensions?.[0] as unknown as { presentation: { holds?: string[]; requiresBrowser?: string } })
      .presentation;
  const holdsOf = (config: MfeManifestConfig) => presentationOf(config).holds;

  it("reads a project tab of an entry that names the old frame property as the editor's, asking for Construct Browser", () => {
    const legacy = { entries: [frame(STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL_LEGACY)], extensions: [tab({ level: 'project', kit: 'some-editor' })] };
    expect(holdsOf(legacy)).toEqual(['some-editor', EDITOR_TAB]);
    expect(presentationOf(legacy).requiresBrowser).toBe('construct');
    // Refused where this browser may not open an editor, as its route was before.
    const refused = availableScreens(
      (withLegacyEditorClaims(legacy).extensions ?? []) as unknown as StudioScreenExtension[],
      null,
      null,
      true
    ).refused;
    expect(refused).toEqual({ '/editor': 'construct_browser' });
  });

  it('reads nothing into a tab that claims names, of the new property, of no kit, or off the project level', () => {
    const legacy = frame(STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL_LEGACY);
    expect(holdsOf({ entries: [legacy], extensions: [tab({ level: 'project', kit: 'ed', holds: ['other'] })] })).toEqual(['other']);
    expect(holdsOf({ entries: [frame(STUDIO_SHARED_PROPERTY_EDITOR_FRAME_URL)], extensions: [tab({ level: 'project', kit: 'ed' })] })).toBeUndefined();
    expect(holdsOf({ entries: [legacy], extensions: [tab({ level: 'project' })] })).toBeUndefined();
    expect(holdsOf({ entries: [legacy], extensions: [tab({ level: 'workspace', kit: 'ed' })] })).toBeUndefined();
    expect(holdsOf({ entries: [legacy], extensions: [tab({ level: 'project', kit: 'ed' }, 'another.domain')] })).toBeUndefined();
  });
});
