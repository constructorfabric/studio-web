// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('spec-graph-mfe-app')
);
const services = vi.hoisted(() => ({
  ModelKeysApiService: class ModelKeysApiService {},
  SpecGraphApiService: class SpecGraphApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({ authShared: frontx.authShared }));
vi.mock('@constructor-studio/assistant-shared', () => ({ ModelKeysApiService: services.ModelKeysApiService }));
vi.mock('./api/SpecGraphApiService', () => ({ SpecGraphApiService: services.SpecGraphApiService }));

describe('spec-graph-mfe init', () => {
  it('registers its API services before building the app, with authShared last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.SpecGraphApiService, services.ModelKeysApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
