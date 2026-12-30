// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('people-mfe-app')
);
const services = vi.hoisted(() => ({
  PeopleApiService: class PeopleApiService {},
  AccountsApiService: class AccountsApiService {},
  WorkSignalsApiService: class WorkSignalsApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({
  authShared: frontx.authShared,
  PeopleApiService: services.PeopleApiService,
  AccountsApiService: services.AccountsApiService,
}));
vi.mock('./api/WorkSignalsApiService', () => ({ WorkSignalsApiService: services.WorkSignalsApiService }));

describe('people-mfe init', () => {
  it('registers its API services before building the app, with authShared last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.PeopleApiService, services.WorkSignalsApiService, services.AccountsApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
