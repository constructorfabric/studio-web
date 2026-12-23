import { describe, expect, it, vi } from 'vitest';

const build = vi.fn(() => ({ id: 'activity-mfe-artifacts-app' }));
const use = vi.fn();
const createFrontX = vi.fn(() => ({ use }));
const register = vi.fn();
const initialize = vi.fn();
const registerSlice = vi.fn();
const effects = vi.fn(() => 'effects-plugin');
const queryCacheShared = vi.fn(() => 'query-cache-shared-plugin');
const i18n = vi.fn(() => 'i18n-plugin');
use.mockImplementation(() => ({ use, build }));

vi.mock('@gears-frontx/react', () => ({
  createFrontX,
  apiRegistry: { register, initialize },
  registerSlice,
  effects,
  i18n,
  queryCacheShared,
}));

const services = vi.hoisted(() => ({
  AccountsApiService: class AccountsApiService {},
  ArtifactIngestApiService: class ArtifactIngestApiService {},
  ConnectorsApiService: class ConnectorsApiService {},
  DocumentsApiService: class DocumentsApiService {},
  StudioEventsApiService: class StudioEventsApiService {},
  StudioTasksApiService: class StudioTasksApiService {},
}));
const { authShared, initArtifactSyncEffects, initDocumentUploadEffects } = vi.hoisted(() => ({
  authShared: vi.fn(() => 'auth-shared-plugin'),
  initArtifactSyncEffects: vi.fn(),
  initDocumentUploadEffects: vi.fn(),
}));
vi.mock('@constructor-studio/mfe-shared', () => ({
  AccountsApiService: services.AccountsApiService,
  ConnectorsApiService: services.ConnectorsApiService,
  StudioEventsApiService: services.StudioEventsApiService,
  StudioTasksApiService: services.StudioTasksApiService,
  authShared,
  createProjectScope: () => ({ id: 'the-scope' }),
}));
vi.mock('@constructor-studio/mfe-shared/artifacts', () => ({
  ArtifactIngestApiService: services.ArtifactIngestApiService,
}));
vi.mock('@constructor-studio/mfe-shared/artifacts/sync', () => ({
  artifactSyncSlice: { name: 'artifacts/sync' },
  initArtifactSyncEffects,
}));
vi.mock('@constructor-studio/project-specs-shared/documents', () => ({ DocumentsApiService: services.DocumentsApiService }));
vi.mock('@constructor-studio/project-specs-shared/documents/upload', () => ({
  documentUploadSlice: { name: 'documents/upload' },
  initDocumentUploadEffects,
}));

describe('activity-mfe artifacts init', () => {
  it("registers the tab's API services before building its app, and the shared engines after it", async () => {
    const module = await import('./artifactsInit');
    const { projectScope } = await import('./scope');

    expect(register.mock.calls.map(([service]) => service)).toEqual([
      services.ArtifactIngestApiService,
      services.DocumentsApiService,
      services.AccountsApiService,
      services.ConnectorsApiService,
      services.StudioTasksApiService,
      services.StudioEventsApiService,
    ]);
    expect(initialize).toHaveBeenCalledTimes(1);
    expect(Math.max(...register.mock.invocationCallOrder)).toBeLessThan(build.mock.invocationCallOrder[0]);
    // authShared last: without it every read goes out with no bearer (401).
    expect(use.mock.calls).toEqual([
      ['effects-plugin'],
      ['i18n-plugin'],
      ['query-cache-shared-plugin'],
      ['auth-shared-plugin'],
    ]);
    expect(module.mfeApp).toEqual({ id: 'activity-mfe-artifacts-app' });

    expect(registerSlice.mock.calls.map(([slice]) => (slice as { name: string }).name)).toEqual([
      'artifacts/sync',
      'documents/upload',
    ]);
    // Each engine runs on this realm's own scope, the one the root sets.
    const dispatch = vi.fn();
    for (const [, init] of registerSlice.mock.calls) (init as (d: unknown) => void)(dispatch);
    expect(initArtifactSyncEffects).toHaveBeenCalledWith(dispatch, module.mfeApp, projectScope);
    expect(initDocumentUploadEffects).toHaveBeenCalledWith(dispatch, module.mfeApp, projectScope);
  });
});
