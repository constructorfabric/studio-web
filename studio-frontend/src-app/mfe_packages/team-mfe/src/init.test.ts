// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('team-mfe-app')
);
const services = vi.hoisted(() => ({
  PeopleApiService: class PeopleApiService {},
  AccountsApiService: class AccountsApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({
  authShared: frontx.authShared,
  PeopleApiService: services.PeopleApiService,
  AccountsApiService: services.AccountsApiService,
}));

describe('team-mfe init', () => {
  it('registers its API services before building the app, with authShared last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.PeopleApiService, services.AccountsApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
