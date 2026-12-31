// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('activity-mfe-app')
);
const services = vi.hoisted(() => ({
  ActivityApiService: class ActivityApiService {},
  ProjectPathApiService: class ProjectPathApiService {},
  SourceLanguagesApiService: class SourceLanguagesApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({ authShared: frontx.authShared }));
vi.mock('./api/ActivityApiService', () => ({ ActivityApiService: services.ActivityApiService }));
vi.mock('./api/ProjectPathApiService', () => ({ ProjectPathApiService: services.ProjectPathApiService }));
vi.mock('./api/SourceLanguagesApiService', () => ({ SourceLanguagesApiService: services.SourceLanguagesApiService }));

describe('activity-mfe init', () => {
  it('registers its API services before building the app, with authShared last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.ActivityApiService, services.ProjectPathApiService, services.SourceLanguagesApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
