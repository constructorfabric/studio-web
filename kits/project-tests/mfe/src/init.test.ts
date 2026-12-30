// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('tests-mfe-app')
);
const services = vi.hoisted(() => ({
  TestsApiService: class TestsApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({ authShared: frontx.authShared }));
vi.mock('./api/TestsApiService', () => ({ TestsApiService: services.TestsApiService }));

describe('tests-mfe init', () => {
  it('registers its API service before building the app, with authShared last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.TestsApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
