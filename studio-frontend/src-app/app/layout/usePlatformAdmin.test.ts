import { describe, expect, it } from 'vitest';
import type { StudioScreenExtension } from '@/app/mfe/screenLevels';
import { isPlatformAdminLevel, offeredAdminLevels } from './usePlatformAdmin';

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
