import { describe, expect, it, vi } from 'vitest';

const build = vi.fn(() => ({ id: 'document-types-mfe-app' }));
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
  StudioEventsApiService: class StudioEventsApiService {},
  StudioTasksApiService: class StudioTasksApiService {},
  DocumentsApiService: class DocumentsApiService {},
  DocumentTypesApiService: class DocumentTypesApiService {},
  SpecQualityApiService: class SpecQualityApiService {},
}));
const { authShared, initDocumentUploadEffects, initSpecsScopeEffects, initSpecsCheckEffects, initTypeDecisionEffects } =
  vi.hoisted(() => ({
    authShared: vi.fn(() => 'auth-shared-plugin'),
    initDocumentUploadEffects: vi.fn(),
    initSpecsScopeEffects: vi.fn(),
    initSpecsCheckEffects: vi.fn(),
    initTypeDecisionEffects: vi.fn(),
  }));
vi.mock('@constructor-studio/mfe-shared', () => ({
  AccountsApiService: services.AccountsApiService,
  StudioEventsApiService: services.StudioEventsApiService,
  StudioTasksApiService: services.StudioTasksApiService,
  authShared,
  createProjectScope: () => ({ id: 'the-scope' }),
}));
vi.mock('@constructor-studio/project-specs-shared/documents', () => ({ DocumentsApiService: services.DocumentsApiService }));
vi.mock('@constructor-studio/project-specs-shared/documents/upload', () => ({
  documentUploadSlice: { name: 'documents/upload' },
  initDocumentUploadEffects,
}));
vi.mock('./api/DocumentTypesApiService', () => ({ DocumentTypesApiService: services.DocumentTypesApiService }));
vi.mock('./api/SpecQualityApiService', () => ({ SpecQualityApiService: services.SpecQualityApiService }));
vi.mock('./effects/specsScopeEffects', () => ({ initSpecsScopeEffects }));
vi.mock('./effects/specsCheckEffects', () => ({ initSpecsCheckEffects }));
vi.mock('./effects/typeDecisionEffects', () => ({ initTypeDecisionEffects }));
vi.mock('./slices/specsScopeSlice', () => ({ specsScopeSlice: { name: 'projects/specsScope' } }));
vi.mock('./slices/specsFilterSlice', () => ({ specsFilterSlice: { name: 'projects/specsFilter' } }));
vi.mock('./slices/typeDecisionSlice', () => ({ typeDecisionSlice: { name: 'projects/typeDecision' } }));
vi.mock('./slices/specsCheckSlice', () => ({ specsCheckSlice: { name: 'projects/specsCheck' } }));

describe('document-types-mfe init', () => {
  it('registers its API services before building the app, and Specs\' slices after it', async () => {
    const module = await import('./init');
    const { projectScope } = await import('./scope');

    // studio-documents twice (Document types' and the shared client), studio-spec-quality,
    // account-management, studio-events and studio-tasks.
    expect(register.mock.calls.map(([service]) => service)).toEqual([
      services.DocumentTypesApiService,
      services.DocumentsApiService,
      services.SpecQualityApiService,
      services.AccountsApiService,
      services.StudioEventsApiService,
      services.StudioTasksApiService,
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
    expect(module.mfeApp).toEqual({ id: 'document-types-mfe-app' });

    expect(registerSlice.mock.calls.map(([slice]) => (slice as { name: string }).name)).toEqual([
      'projects/specsScope',
      'projects/specsFilter',
      'projects/typeDecision',
      'projects/specsCheck',
      'documents/upload',
    ]);
    expect(build.mock.invocationCallOrder[0]).toBeLessThan(registerSlice.mock.invocationCallOrder[0]);
    expect(registerSlice).toHaveBeenCalledWith({ name: 'projects/specsCheck' }, initSpecsCheckEffects);

    // The wrapped effects take the app and, where they follow a project, the root's scope.
    const effectOf = (name: string) =>
      registerSlice.mock.calls.find(([slice]) => (slice as { name: string }).name === name)?.[1] as (
        dispatch: unknown
      ) => void;
    effectOf('projects/specsScope')('dispatch');
    expect(initSpecsScopeEffects).toHaveBeenCalledWith('dispatch', module.mfeApp, projectScope);
    effectOf('documents/upload')('dispatch');
    expect(initDocumentUploadEffects).toHaveBeenCalledWith('dispatch', module.mfeApp, projectScope);
    effectOf('projects/typeDecision')('dispatch');
    expect(initTypeDecisionEffects).toHaveBeenCalledWith('dispatch', module.mfeApp);
  });
});
