// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { AvailableScreens, ShellTab } from './screens';
import { landingRoute } from './landing';

const tab = (route: string, more: Partial<ShellTab> = {}): ShellTab => ({
  level: 'project',
  route,
  label: route,
  icon: null,
  placement: 'main',
  order: 10,
  kit: null,
  modelTab: route.split('/').pop() ?? route,
  entry: 'entry',
  ...more,
});

const published = (tabs: ShellTab[], routes = tabs.map((t) => t.route)): AvailableScreens => ({
  routes,
  kits: null,
  tabs,
});

describe('landingRoute', () => {
  const claimed = tab('/projects/artifacts', { kit: 'project-git', order: 20, landing: ['first-import', 'uploads'] });

  it('is the project tab whose kit claims the moment, wherever it shows', () => {
    const value = published([tab('/projects/overview'), claimed]);
    expect(landingRoute(value, 'first-import')).toBe('/projects/artifacts');
    expect(landingRoute(value, 'uploads')).toBe('/projects/artifacts');
  });

  it('is none when no tab claims the moment', () => {
    expect(landingRoute(published([tab('/projects/overview'), tab('/projects/specs')]), 'first-import')).toBeNull();
  });

  it("is none when the claiming tab's kit is off where the person is", () => {
    expect(landingRoute(published([tab('/projects/overview'), claimed], ['/projects/overview']), 'first-import')).toBeNull();
  });

  it('takes no tab of another level, and the first of the project level in order', () => {
    const other = tab('/organization/x', { level: 'organization', landing: ['first-import'] });
    const later = tab('/projects/later', { order: 90, landing: ['first-import'] });
    expect(landingRoute(published([other, claimed, later]), 'first-import')).toBe('/projects/artifacts');
    expect(landingRoute(published([other]), 'first-import')).toBeNull();
  });

  it('is none before the shell publishes its tabs, or from a shell that does not', () => {
    expect(landingRoute(undefined, 'first-import')).toBeNull();
    expect(landingRoute({ routes: [], kits: null }, 'first-import')).toBeNull();
  });
});
