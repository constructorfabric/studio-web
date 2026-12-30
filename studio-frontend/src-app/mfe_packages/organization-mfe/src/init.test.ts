// @vitest-environment node
import { describe, expect, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('organization-mfe-app')
);
const { services, homeSlice, initHomeEffects } = vi.hoisted(() => ({
  services: {
    _BlankApiService: class _BlankApiService {},
    AccountsApiService: class AccountsApiService {},
    OverviewApiService: class OverviewApiService {},
    BackgroundApiService: class BackgroundApiService {},
    InboxApiService: class InboxApiService {},
    OrganizationSettingsApiService: class OrganizationSettingsApiService {},
    TenantRemovalApiService: class TenantRemovalApiService {},
  },
  homeSlice: { name: '_blank/home' },
  initHomeEffects: vi.fn(),
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({
  authShared: frontx.authShared,
  AccountsApiService: services.AccountsApiService,
  TenantRemovalApiService: services.TenantRemovalApiService,
}));
vi.mock('./api/_BlankApiService', () => ({ _BlankApiService: services._BlankApiService }));
vi.mock('./api/OverviewApiService', () => ({ OverviewApiService: services.OverviewApiService }));
vi.mock('./api/BackgroundApiService', () => ({ BackgroundApiService: services.BackgroundApiService }));
vi.mock('./api/InboxApiService', () => ({ InboxApiService: services.InboxApiService }));
vi.mock('./api/OrganizationSettingsApiService', () => ({
  OrganizationSettingsApiService: services.OrganizationSettingsApiService,
}));
vi.mock('./slices/homeSlice', () => ({ homeSlice }));
vi.mock('./effects/homeEffects', () => ({ initHomeEffects }));

describe('organization-mfe init', () => {
  it('registers its services before building the app, and its slice after it', async () => {
    // The scaffold's, the accounts client, the overview, background work and
    // the person's Inbox, the organization's settings, and deleting tenants.
    // No mock map: this MFE talks to real gears, so it needs the host's bearer.
    await expectMfeInit(frontx, () => import('./init'), {
      services: [
        services._BlankApiService,
        services.AccountsApiService,
        services.OverviewApiService,
        services.BackgroundApiService,
        services.InboxApiService,
        services.OrganizationSettingsApiService,
        services.TenantRemovalApiService,
      ],
      plugins: ['effects', 'i18n', 'query-cache-shared', 'auth-shared'],
    });
    expect(frontx.registerSlice).toHaveBeenCalledWith(homeSlice, initHomeEffects);
    expect(frontx.build.mock.invocationCallOrder[0]).toBeLessThan(frontx.registerSlice.mock.invocationCallOrder[0]);
  });
});
