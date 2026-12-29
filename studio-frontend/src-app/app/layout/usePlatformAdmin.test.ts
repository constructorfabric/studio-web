import { describe, expect, it, vi } from 'vitest';
import type { StudioScreenExtension } from '@/app/mfe/screenLevels';

const { state } = vi.hoisted(() => ({ state: { 'app/context': {} as Record<string, unknown> } }));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useAppSelector: (selector: (s: Record<string, unknown>) => unknown) => selector(state),
}));

import { isPlatformAdminLevel, offeredAdminLevels, useMayAdministerOrganization } from './usePlatformAdmin';

const screen = (id: string, level: string) =>
  ({ id, presentation: { label: id, route: `/${id}`, level } }) as unknown as StudioScreenExtension;

describe('the platform and Admin levels', () => {
  const both = [screen('kits', 'platform'), screen('orgs', 'admin'), screen('people', 'organization')];

  it('are offered to the platform administrator once a screen lives there', () => {
    expect(offeredAdminLevels(both, true)).toEqual({ platform: true, admin: true });
    expect(offeredAdminLevels([screen('people', 'organization')], true)).toEqual({ platform: false, admin: false });
  });

  it('are offered to nobody else', () => {
    expect(offeredAdminLevels(both, false)).toEqual({ platform: false, admin: false });
  });

  it('are the two levels above the organization', () => {
    expect(['platform', 'organization', 'workspace', 'project', 'admin'].filter(isPlatformAdminLevel)).toEqual([
      'platform',
      'admin',
    ]);
  });
});

describe("administering the organization in scope", () => {
  it("is the backend's answer on the caller's memberships", () => {
    state['app/context'] = { platformAdmin: false, access: 'ready', administeredOrgs: ['o1'] };
    expect(useMayAdministerOrganization('o1')).toBe(true);
    expect(useMayAdministerOrganization('o2')).toBe(false);
  });

  it("is every organization's for the platform administrator", () => {
    state['app/context'] = { platformAdmin: true, access: 'ready', administeredOrgs: [] };
    expect(useMayAdministerOrganization('o2')).toBe(true);
    state['app/context'] = { platformAdmin: false, access: 'platform', administeredOrgs: [] };
    expect(useMayAdministerOrganization('o2')).toBe(true);
  });

  it('is nobody\'s before the context resolved, and never with no organization in scope', () => {
    state['app/context'] = { platformAdmin: false, access: 'loading', administeredOrgs: [] };
    expect(useMayAdministerOrganization('o1')).toBe(false);
    state['app/context'] = { platformAdmin: true, access: 'ready', administeredOrgs: [] };
    expect(useMayAdministerOrganization(null)).toBe(false);
  });
});
