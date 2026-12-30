// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('costs-mfe-app')
);
const services = vi.hoisted(() => ({
  CostsApiService: class CostsApiService {},
  AccountsApiService: class AccountsApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({
  authShared: frontx.authShared,
  AccountsApiService: services.AccountsApiService,
}));
vi.mock('./api/CostsApiService', () => ({ CostsApiService: services.CostsApiService }));

describe('costs-mfe init', () => {
  it('registers its API services before building the app, with authShared last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.CostsApiService, services.AccountsApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
