// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('gears-matcher-mfe-app')
);
const services = vi.hoisted(() => ({
  ConnectorsApiService: class ConnectorsApiService {},
  AssemblyApiService: class AssemblyApiService {},
  GearsMatcherApiService: class GearsMatcherApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({
  authShared: frontx.authShared,
  ConnectorsApiService: services.ConnectorsApiService,
}));
vi.mock('@constructor-studio/project-product-shared/assembly', () => ({
  AssemblyApiService: services.AssemblyApiService,
}));
vi.mock('./api/GearsMatcherApiService', () => ({ GearsMatcherApiService: services.GearsMatcherApiService }));

describe('gears-matcher-mfe init', () => {
  it('registers its API services before building the app, with authShared last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.GearsMatcherApiService, services.AssemblyApiService, services.ConnectorsApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
