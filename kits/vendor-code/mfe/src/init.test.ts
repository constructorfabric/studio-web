// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('vendor-code-mfe-app')
);
const services = vi.hoisted(() => ({
  VendorCodeApiService: class VendorCodeApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({ authShared: frontx.authShared }));
vi.mock('./api/VendorCodeApiService', () => ({ VendorCodeApiService: services.VendorCodeApiService }));

describe('vendor-code-mfe init', () => {
  it('registers its API service before building the app, with authShared last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.VendorCodeApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
