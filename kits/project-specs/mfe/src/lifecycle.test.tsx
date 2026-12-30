import { describe, expect, it, vi } from 'vitest';
import { WorkspaceProvider } from '@constructor-studio/mfe-shared';
import { expectLifecycleApp, lifecycleContent } from '@constructor-studio/shell-sdk/testing';

vi.mock('./init', () => ({ mfeApp: { id: 'document-types-mfe-app' } }));
vi.mock('./screens/document-types/DocumentTypesScreen', () => ({ DocumentTypesScreen: () => null }));
vi.mock('./SpecsRoot', () => ({ SpecsRoot: () => null }));
vi.mock('./SourcesUploadsRoot', () => ({ SourcesUploadsRoot: () => null }));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) =>
  (await import('@constructor-studio/shell-sdk/testing')).withFakeStudioMfeLifecycle(await importOriginal<object>())
);

import { DocumentTypesScreen } from './screens/document-types/DocumentTypesScreen';
import { SpecsRoot } from './SpecsRoot';
import { SourcesUploadsRoot } from './SourcesUploadsRoot';
import documentTypes from './lifecycle';
import specs from './specsLifecycle';
import sourcesUploads from './sourcesUploadsLifecycle';
import artifactsUploads from './artifactsUploadsLifecycle';

describe('document-types-mfe lifecycles', () => {
  it('bind the kit app to each entry the shell mounts: Document types, Specs and the Sources and Artifacts uploads contributions', () => {
    expectLifecycleApp([documentTypes, specs, sourcesUploads, artifactsUploads], 'document-types-mfe-app');
  });

  it('draw their own screen, Document types under the workspace in scope and the uploads in their own place', () => {
    expect(lifecycleContent(documentTypes).types).toEqual([WorkspaceProvider, DocumentTypesScreen]);
    expect(lifecycleContent(specs).types).toEqual([SpecsRoot]);
    expect(lifecycleContent(sourcesUploads)).toEqual({ types: [SourcesUploadsRoot], props: {} });
    expect(lifecycleContent(artifactsUploads)).toEqual({ types: [SourcesUploadsRoot], props: { place: 'artifacts' } });
  });
});
