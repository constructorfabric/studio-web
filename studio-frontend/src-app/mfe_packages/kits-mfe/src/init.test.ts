// @vitest-environment node
import { describe, expect, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('kits-mfe-app')
);
const { services, homeSlice, initHomeEffects, mock } = vi.hoisted(() => ({
  services: {
    _BlankApiService: class _BlankApiService {},
    KitsApiService: class KitsApiService {},
    ConnectionsApiService: class ConnectionsApiService {},
    KitPageApiService: class KitPageApiService {},
  },
  homeSlice: { name: '_blank/home' },
  initHomeEffects: vi.fn(),
  mock: vi.fn(() => 'mock-plugin'),
}));

vi.mock('@gears-frontx/react', () => ({ ...frontx.module, mock }));
vi.mock('@constructor-studio/mfe-shared', () => ({ authShared: frontx.authShared }));
vi.mock('./api/_BlankApiService', () => ({ _BlankApiService: services._BlankApiService }));
vi.mock('./api/KitsApiService', () => ({
  KitsApiService: services.KitsApiService,
  ConnectionsApiService: services.ConnectionsApiService,
  KitPageApiService: services.KitPageApiService,
}));
vi.mock('./slices/homeSlice', () => ({ homeSlice }));
vi.mock('./effects/homeEffects', () => ({ initHomeEffects }));

describe('kits-mfe init', () => {
  it('registers its services before building the app, and its slice after it', async () => {
    // The template's service, the kit library's catalogue, the organization's
    // connections (a kit from a repository), and what a kit's page reads
    // beside them (screen previews, the model).
    await expectMfeInit(frontx, () => import('./init'), {
      services: [
        services._BlankApiService,
        services.KitsApiService,
        services.ConnectionsApiService,
        services.KitPageApiService,
      ],
      plugins: ['effects', 'i18n', 'query-cache-shared', 'mock', 'auth-shared'],
    });
    expect(frontx.registerSlice).toHaveBeenCalledWith(homeSlice, initHomeEffects);
    expect(frontx.build.mock.invocationCallOrder[0]).toBeLessThan(frontx.registerSlice.mock.invocationCallOrder[0]);
  });
});
