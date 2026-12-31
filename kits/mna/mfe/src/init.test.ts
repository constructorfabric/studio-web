// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('mna-mfe-app')
);
const services = vi.hoisted(() => ({
  MnaApiService: class MnaApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({ authShared: frontx.authShared }));
vi.mock('./api/MnaApiService', () => ({ MnaApiService: services.MnaApiService }));

describe('mna-mfe init', () => {
  it('registers its API service before building the app, with authShared last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.MnaApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
