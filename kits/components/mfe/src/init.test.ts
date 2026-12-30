// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('components-mfe-app')
);
const services = vi.hoisted(() => ({
  AccountsApiService: class AccountsApiService {},
  ComponentsApiService: class ComponentsApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({
  authShared: frontx.authShared,
  AccountsApiService: services.AccountsApiService,
}));
vi.mock('./api/ComponentsApiService', () => ({ ComponentsApiService: services.ComponentsApiService }));

describe('components-mfe init', () => {
  it('registers the catalogue’s and the accounts services before building the app, with authShared last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.ComponentsApiService, services.AccountsApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
