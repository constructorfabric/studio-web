import React from 'react';
import { act, render } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { createMfeBridgeFixture } from '@frontx-test-utils/createMfeBridgeFixture';
import { STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE } from './hostProperties';
import {
  isAvailableScreens,
  kitAvailable,
  projectTabRoute,
  claimedTabRoute,
  routeAvailable,
  routeRefusal,
  shellTabsOf,
  useScreenAvailability,
  type AvailableScreens,
  type ScreenAvailability,
  type ShellTab,
} from './screens';

const known: AvailableScreens = { routes: ['/organization/overview', '/issues'], kits: ['project-issues'] };

describe('routeAvailable / kitAvailable', () => {
  it('offers a route the shell lists and refuses one it does not', () => {
    expect(routeAvailable(known, '/issues')).toBe(true);
    expect(routeAvailable(known, '/releases')).toBe(false);
    expect(routeAvailable(known, null)).toBe(false);
  });

  it('counts everything as available before the shell knows', () => {
    expect(routeAvailable(null, '/releases')).toBe(true);
    expect(kitAvailable(null, 'product-releases')).toBe(true);
    expect(kitAvailable({ routes: [], kits: null }, 'product-releases')).toBe(true);
  });

  it("knows an installed kit from one that is not, and an item with no kit is the shell's", () => {
    expect(kitAvailable(known, 'project-issues')).toBe(true);
    expect(kitAvailable(known, 'project-lifecycle')).toBe(false);
    expect(kitAvailable(known, null)).toBe(true);
  });

  it('accepts only the shape the shell publishes', () => {
    expect(isAvailableScreens(known)).toBe(true);
    expect(isAvailableScreens({ routes: [], kits: null })).toBe(true);
    expect(isAvailableScreens({ routes: '/x', kits: null })).toBe(false);
    expect(isAvailableScreens(null)).toBe(false);
  });

  it("reads the shell's registered tabs, and none from a shell that publishes none", () => {
    const tab = {
      level: 'project',
      route: '/issues',
      label: 'Issues',
      icon: null,
      placement: 'main',
      order: 30,
      kit: 'project-issues',
      modelTab: 'issues',
      entry: 'gts.x~constructor_studio.issues.mfe.main.v1',
    };
    expect(shellTabsOf({ ...known, tabs: [tab, { route: 7 }] })).toEqual([tab]);
    expect(shellTabsOf(known)).toBeNull();
    expect(shellTabsOf(null)).toBeNull();
  });

  it('names why a route that shows may not be opened from this browser, and refuses nothing unknown', () => {
    const refused: AvailableScreens = { ...known, routes: [...known.routes, '/space'], refused: { '/space': 'construct_browser' } };
    expect(isAvailableScreens(refused)).toBe(true);
    expect(isAvailableScreens({ ...known, refused: { '/space': 7 } })).toBe(false);
    expect(routeRefusal(refused, '/space')).toBe('construct_browser');
    expect(routeRefusal(refused, '/issues')).toBeNull();
    expect(routeRefusal(refused, 'toString')).toBeNull();
    expect(routeRefusal(known, '/space')).toBeNull();
    expect(routeRefusal(null, '/space')).toBeNull();
  });
});

/** A registered tab as the shell publishes it: fixture kits and routes. */
const tab = (route: string, kit: string | null, more: Partial<ShellTab> = {}): ShellTab => ({
  level: 'project',
  route,
  label: route,
  icon: null,
  placement: 'main',
  order: 10,
  kit,
  modelTab: route.split('/').filter(Boolean).pop() ?? route,
  entry: 'entry',
  ...more,
});

const TABS: ShellTab[] = [
  tab('/projects/sources', null),
  tab('/projects/notes', 'notes-kit', { modelTab: 'notes' }),
  // A tab the model knows by another name than its route says.
  tab('/graph', 'graph-kit', { modelTab: 'model' }),
  tab('/questions', 'graph-kit', { holds: ['findings'] }),
  tab('/workbench', 'editor-kit', { holds: ['editor'] }),
  tab('/shipping', 'ship-kit'),
  tab('/assembly', 'parts-kit', { modelTab: 'parts' }),
  tab('/notes', 'notes-kit', { level: 'organization', modelTab: 'notes' }),
  tab('/hosts', 'ship-kit', { level: 'organization', holds: ['environment'] }),
  tab('/rollouts', 'ship-kit', { holds: ['environment'] }),
];

describe('claimedTabRoute', () => {
  it("finds the tab on a level whose kit claims a name, and none on another level's claim", () => {
    expect(claimedTabRoute(TABS, 'organization', 'environment')).toBe('/hosts');
    expect(claimedTabRoute(TABS, 'project', 'environment')).toBe('/rollouts');
    expect(claimedTabRoute(TABS, 'workspace', 'environment')).toBeNull();
    // A tab's own name is no claim.
    expect(claimedTabRoute(TABS, 'organization', 'notes')).toBeNull();
    expect(claimedTabRoute(null, 'project', 'environment')).toBeNull();
  });
});

describe('projectTabRoute', () => {
  it('finds a project tab by its name in the model, else by its route', () => {
    expect(projectTabRoute(TABS, 'sources')).toBe('/projects/sources');
    expect(projectTabRoute(TABS, 'notes')).toBe('/projects/notes');
    expect(projectTabRoute(TABS, 'model')).toBe('/graph');
    expect(projectTabRoute(TABS, 'parts')).toBe('/assembly');
    expect(projectTabRoute(TABS, 'shipping')).toBe('/shipping');
  });

  it('finds a tab by a name its kit claims for it, and a claimed key over the tab the status names', () => {
    expect(projectTabRoute(TABS, 'editor')).toBe('/workbench');
    expect(projectTabRoute(TABS, 'model', 'findings')).toBe('/questions');
    // A key nobody claims leaves the tab the status names.
    expect(projectTabRoute(TABS, 'model', 'stuck')).toBe('/graph');
  });

  it('answers nothing where no project tab answers, the kit that brings it is off, or the tabs are not known', () => {
    expect(projectTabRoute(TABS, 'pulls')).toBeNull();
    expect(projectTabRoute(TABS, null)).toBeNull();
    // The organization's tab of the same name is not a project's.
    expect(projectTabRoute(TABS.filter((t) => t.route !== '/projects/notes'), 'notes')).toBeNull();
    expect(projectTabRoute([], 'model', 'findings')).toBeNull();
    expect(projectTabRoute(null, 'sources')).toBeNull();
  });

  it('reads the claims the shell publishes, and leaves out a malformed one', () => {
    expect(shellTabsOf({ ...known, tabs: [TABS[3]] })?.[0].holds).toEqual(['findings']);
    expect(shellTabsOf({ ...known, tabs: [{ ...TABS[3], holds: 'findings' }] })).toEqual([]);
  });
});

describe('useScreenAvailability', () => {
  it('follows what the shell publishes', () => {
    const fixture = createMfeBridgeFixture({
      domainId: 'screen',
      instanceId: 'inst',
      initialProperties: { [STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE]: null as unknown as string },
    });
    let seen: ScreenAvailability | null = null;
    const Probe: React.FC = () => {
      seen = useScreenAvailability({ bridge: fixture.bridge });
      return null;
    };
    render(<Probe />);
    expect(seen!.route('/releases')).toBe(true);
    act(() => fixture.setProperty(STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE, known as unknown as string));
    expect(seen!.route('/releases')).toBe(false);
    expect(seen!.route('/issues')).toBe(true);
    expect(seen!.kit('project-lifecycle')).toBe(false);
  });

  it('finds the project tab a status names once the shell publishes its tabs, and none before', () => {
    const fixture = createMfeBridgeFixture({
      domainId: 'screen',
      instanceId: 'inst',
      initialProperties: { [STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE]: null as unknown as string },
    });
    let seen: ScreenAvailability | null = null;
    const Probe: React.FC = () => {
      seen = useScreenAvailability({ bridge: fixture.bridge });
      return null;
    };
    render(<Probe />);
    expect(seen!.projectTab('model')).toBeNull();
    act(() => fixture.setProperty(STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE, { ...known, tabs: TABS } as unknown as string));
    expect(seen!.projectTab('model')).toBe('/graph');
    expect(seen!.projectTab('model', 'findings')).toBe('/questions');
    act(() => fixture.setProperty(STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE, known as unknown as string));
    expect(seen!.projectTab('model')).toBeNull();
  });
});
