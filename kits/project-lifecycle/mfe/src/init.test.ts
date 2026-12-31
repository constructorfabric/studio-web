// @vitest-environment node
import { describe, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('project-templates-mfe-app')
);
const services = vi.hoisted(() => ({
  ProjectTemplatesApiService: class ProjectTemplatesApiService {},
  ProjectPhaseApiService: class ProjectPhaseApiService {},
}));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({ authShared: frontx.authShared }));
vi.mock('./api/ProjectTemplatesApiService', () => ({ ProjectTemplatesApiService: services.ProjectTemplatesApiService }));
vi.mock('./api/ProjectPhaseApiService', () => ({ ProjectPhaseApiService: services.ProjectPhaseApiService }));

describe('project-templates-mfe init', () => {
  it('registers its API services before building the app, with authShared last', async () => {
    await expectMfeInit(frontx, () => import('./init'), {
      services: [services.ProjectTemplatesApiService, services.ProjectPhaseApiService],
      plugins: ['i18n', 'query-cache-shared', 'auth-shared'],
    });
  });
});
