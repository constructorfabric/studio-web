// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('domain-model-mfe-app')
);
const services = vi.hoisted(() => ({
  DomainModelApiService: class DomainModelApiService {},
  ModelKeysApiService: class ModelKeysApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({ authShared: frontx.authShared }));
vi.mock('./api/DomainModelApiService', () => ({ DomainModelApiService: services.DomainModelApiService }));
vi.mock('@constructor-studio/assistant-shared', () => ({ ModelKeysApiService: services.ModelKeysApiService }));

describe('domain-model-mfe init', () => {
  it('registers its API services before building the app, with authShared last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.DomainModelApiService, services.ModelKeysApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
