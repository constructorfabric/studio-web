// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('gitea-mfe-app')
);
const services = vi.hoisted(() => ({ GiteaApiService: class GiteaApiService {} }));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({ authShared: frontx.authShared }));
vi.mock('./api/GiteaApiService', () => ({ GiteaApiService: services.GiteaApiService }));

describe('gitea-mfe init', () => {
  it('registers its API service before building the app, with its own auth last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.GiteaApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
