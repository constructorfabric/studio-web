// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('admin-mfe-app')
);
const services = vi.hoisted(() => ({
  AccountsApiService: class AccountsApiService {},
  DomainModelApiService: class DomainModelApiService {},
  TenantRemovalApiService: class TenantRemovalApiService {},
  AdminApiService: class AdminApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({
  authShared: frontx.authShared,
  AccountsApiService: services.AccountsApiService,
  DomainModelApiService: services.DomainModelApiService,
  TenantRemovalApiService: services.TenantRemovalApiService,
}));
vi.mock('./api/AdminApiService', () => ({ AdminApiService: services.AdminApiService }));

describe('admin-mfe init', () => {
  it('registers its API services before building the app, with authShared last', async () => {
    // Admin's own, the accounts reads, the Studio domain model (the generic level
    // screens) and studio-organizations' removal of a tenant.
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.AdminApiService, services.AccountsApiService, services.DomainModelApiService, services.TenantRemovalApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
