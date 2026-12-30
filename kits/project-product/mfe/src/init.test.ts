// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('product-mfe-app')
);
const services = vi.hoisted(() => ({
  ProductApiService: class ProductApiService {},
  AssemblyApiService: class AssemblyApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({ authShared: frontx.authShared }));
vi.mock('./api/ProductApiService', () => ({ ProductApiService: services.ProductApiService }));
vi.mock('@constructor-studio/project-product-shared/assembly', () => ({ AssemblyApiService: services.AssemblyApiService }));

describe('product-mfe init', () => {
  it('registers its API services before building the app, with authShared last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.ProductApiService, services.AssemblyApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
