// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('reports-mfe-app')
);
const services = vi.hoisted(() => ({
  ReportsApiService: class ReportsApiService {},
  ConnectorsApiService: class ConnectorsApiService {},
  AccountsApiService: class AccountsApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({
  authShared: frontx.authShared,
  ConnectorsApiService: services.ConnectorsApiService,
  AccountsApiService: services.AccountsApiService,
}));
vi.mock('./api/ReportsApiService', () => ({ ReportsApiService: services.ReportsApiService }));

describe('reports-mfe init', () => {
  it('registers its API services before building the app, with authShared last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.ReportsApiService, services.ConnectorsApiService, services.AccountsApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
