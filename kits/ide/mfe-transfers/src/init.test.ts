// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('ide-transfers-mfe-app')
);
const services = vi.hoisted(() => ({
  TransfersApiService: class TransfersApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({ authShared: frontx.authShared }));
vi.mock('./api/TransfersApiService', () => ({ TransfersApiService: services.TransfersApiService }));

describe('ide-transfers-mfe init', () => {
  it('registers its API service before building the app, with its own auth last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.TransfersApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
