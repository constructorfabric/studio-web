import { describe, expect, it, vi } from 'vitest';
import { expectMfeInit } from '@constructor-studio/shell-sdk/testing';

const frontx = await vi.hoisted(async () =>
  (await import('@constructor-studio/shell-sdk/testing')).frontxInitDouble('document-types-mfe-app')
);
const services = vi.hoisted(() => ({
  AccountsApiService: class AccountsApiService {},
  StudioEventsApiService: class StudioEventsApiService {},
  StudioTasksApiService: class StudioTasksApiService {},
  DocumentsApiService: class DocumentsApiService {},
  DocumentTypesApiService: class DocumentTypesApiService {},
  SpecQualityApiService: class SpecQualityApiService {},
}));
const { initDocumentUploadEffects, initSpecsScopeEffects, initSpecsCheckEffects, initTypeDecisionEffects } =
  vi.hoisted(() => ({
    initDocumentUploadEffects: vi.fn(),
    initSpecsScopeEffects: vi.fn(),
    initSpecsCheckEffects: vi.fn(),
    initTypeDecisionEffects: vi.fn(),
  }));

vi.mock('@gears-frontx/react', () => frontx.module);
vi.mock('@constructor-studio/mfe-shared', () => ({
  AccountsApiService: services.AccountsApiService,
  StudioEventsApiService: services.StudioEventsApiService,
  StudioTasksApiService: services.StudioTasksApiService,
  authShared: frontx.authShared,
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
    const module = await expectMfeInit(frontx, () => import('./init'), {
      services: [
        services.DocumentTypesApiService,
        services.DocumentsApiService,
        services.SpecQualityApiService,
        services.AccountsApiService,
        services.StudioEventsApiService,
        services.StudioTasksApiService,
      ],
      plugins: ['effects', 'i18n', 'query-cache-shared', 'auth-shared'],
    });
    const { projectScope } = await import('./scope');
    const { registerSlice, build } = frontx;

    expect(registerSlice.mock.calls.map(([slice]) => (slice as { name: string }).name)).toEqual([
      'projects/specsScope',
      'projects/specsFilter',
      'projects/typeDecision',
      'projects/specsCheck',
      'documents/upload',
    ]);
    expect(build.mock.invocationCallOrder[0]).toBeLessThan(registerSlice.mock.invocationCallOrder[0]);
    expect(registerSlice).toHaveBeenCalledWith({ name: 'projects/specsCheck' }, initSpecsCheckEffects);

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
