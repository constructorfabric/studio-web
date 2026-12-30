// @vitest-environment node
import { describe, expect, it, vi } from 'vitest';

const build = vi.fn(() => ({ id: 'project-templates-mfe-app' }));
const use = vi.fn();
const createFrontX = vi.fn(() => ({ use }));
const register = vi.fn();
const initialize = vi.fn();
const queryCacheShared = vi.fn(() => 'query-cache-shared-plugin');
const i18n = vi.fn(() => 'i18n-plugin');
use.mockImplementation(() => ({ use, build }));

vi.mock('@gears-frontx/react', () => ({
  createFrontX,
  apiRegistry: { register, initialize },
  i18n,
  queryCacheShared,
}));

const { authShared, ProjectTemplatesApiService, ProjectPhaseApiService } = vi.hoisted(() => ({
  authShared: vi.fn(() => 'auth-shared-plugin'),
  ProjectTemplatesApiService: class ProjectTemplatesApiService {},
  ProjectPhaseApiService: class ProjectPhaseApiService {},
}));
vi.mock('@constructor-studio/mfe-shared', () => ({ authShared }));
vi.mock('./api/ProjectTemplatesApiService', () => ({ ProjectTemplatesApiService }));
vi.mock('./api/ProjectPhaseApiService', () => ({ ProjectPhaseApiService }));

describe('project-templates-mfe init', () => {
  it('registers its API services before building the app', async () => {
    const module = await import('./init');
    // Project templates, and the Overview's phase.
    expect(register.mock.calls.map(([service]) => service)).toEqual([ProjectTemplatesApiService, ProjectPhaseApiService]);
    expect(initialize).toHaveBeenCalledTimes(1);
    expect(register.mock.invocationCallOrder[1]).toBeLessThan(build.mock.invocationCallOrder[0]);
    // authShared last: without it every read goes out with no bearer (401).
    expect(use.mock.calls).toEqual([['i18n-plugin'], ['query-cache-shared-plugin'], ['auth-shared-plugin']]);
    expect(module.mfeApp).toEqual({ id: 'project-templates-mfe-app' });
  });
});
