// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { CatalogPage, InstalledKit, InstalledKits } from '../api/ProjectSettingsApiService';
import { projectKitRows } from './projectKits';

const kit = (kit_slug: string, kind: InstalledKit['kind'], over: Partial<InstalledKit> = {}): InstalledKit => ({
  kit_slug,
  version: '1.0.0',
  kind,
  ...over,
});

const catalog: CatalogPage = {
  items: [
    { slug: 'sample-base', name: 'Sample base', levels: ['organization'] },
    { slug: 'sample-org', name: 'Sample org kit', levels: ['organization', 'project'] },
    { slug: 'sample-own', name: 'Sample own kit', levels: ['project'] },
    { slug: 'sample-more', name: 'Sample more', levels: ['project'] },
    { slug: 'sample-off', name: 'Sample switched off', levels: ['project'], available_in_deployment: false },
    { slug: 'sample-org-only', name: 'Sample org only', levels: ['organization'] },
  ],
  details: [
    { kit: { slug: 'sample-own', name: 'Sample own kit' }, contents: { screens: [{ kind: 'tab', level: 'project', label: 'Board' }, { kind: 'tab', level: 'organization', label: 'Org board' }], model: { tabs: [{ level: 'project', label: 'Risks' }] } } },
  ],
};

const installed: InstalledKits = {
  base: [kit('sample-base', 'base')],
  organization: [kit('sample-org', 'organization')],
  project: [kit('sample-own', 'project')],
  effective: [kit('sample-base', 'base'), kit('sample-org', 'organization'), kit('sample-own', 'project')],
};

describe('projectKitRows', () => {
  it("turns off only the project's own installation, and lists what may be installed for it", () => {
    const rows = projectKitRows(installed, catalog);
    const by = Object.fromEntries(rows.map((row) => [row.slug, row]));
    expect(by['sample-base']).toMatchObject({ on: true, from: 'base', toggle: null, locked: 'base' });
    expect(by['sample-org']).toMatchObject({ on: true, from: 'organization', toggle: null, locked: 'organization' });
    expect(by['sample-own']).toMatchObject({ on: true, from: 'project', toggle: 'remove', locked: null, tabs: ['Board', 'Risks'] });
    expect(by['sample-more']).toMatchObject({ on: false, from: null, toggle: 'install' });
    // Not a project kit, or switched off in this deployment: not offered.
    expect(by['sample-off']).toBeUndefined();
    expect(by['sample-org-only']).toBeUndefined();
    // The kits that apply first, then by name.
    expect(rows.map((row) => row.on)).toEqual([true, true, true, false]);
  });

  it('never turns off a kit the edition requires', () => {
    const required = { ...installed, project: [kit('sample-own', 'project', { required: true })] };
    const own = projectKitRows(required, catalog).find((row) => row.slug === 'sample-own');
    expect(own).toMatchObject({ toggle: null, locked: 'required' });
  });

  it('names a kit by its slug when the catalogue cannot be read', () => {
    const rows = projectKitRows(installed, null);
    expect(rows.map((row) => row.name)).toEqual(['sample-base', 'sample-org', 'sample-own']);
  });
});
