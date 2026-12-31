// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('assistant-mfe-app')
);
const services = vi.hoisted(() => ({ ProfileKeysApiService: class ProfileKeysApiService {} }));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({ authShared: frontx.authShared }));
vi.mock('./api/ProfileKeysApiService', () => ({ ProfileKeysApiService: services.ProfileKeysApiService }));

describe('assistant-mfe init', () => {
  it('registers the profile keys client and builds the app with the shared session last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.ProfileKeysApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
