import { describe, expect, it, vi } from 'vitest';
import type { AppDispatch, FrontXApp } from '@gears-frontx/react';
import { createProjectScope } from '@constructor-studio/mfe-shared';
import { initDocumentUploadEffects } from './uploadEffects';
import { DOCUMENT_UPLOAD_SLICE_KEY, documentUploadSlice, uploadPicked, type DocumentUploadState } from './uploadSlice';
import { pickedEntry } from './documentUpload';

function realm(projectId: string | null) {
  const scope = createProjectScope({ projectId, organizationId: null });
  let state: DocumentUploadState = documentUploadSlice.reducer(undefined, { type: '@@init' });
  const dispatch = vi.fn((action: { type: string; payload?: unknown }) => {
    state = documentUploadSlice.reducer(state, action as never);
    return action;
  });
  const app = {
    store: { getState: () => ({ [DOCUMENT_UPLOAD_SLICE_KEY]: state }), subscribe: () => () => {} },
  } as unknown as FrontXApp;
  initDocumentUploadEffects(dispatch as unknown as AppDispatch, app, scope);
  return { scope, dispatch, state: () => state };
}

describe("the upload panel's project", () => {
  it('is the one the realm has open', () => {
    expect(realm('p-1').state().projectId).toBe('p-1');
  });

  it('empties the panel when the realm opens another project, and keeps it for the same one', () => {
    const { scope, dispatch, state } = realm('p-1');
    dispatch(uploadPicked({ section: 'specs', entries: [pickedEntry('a', 'specs', { name: 'a.md', size: 1 })], batchError: null }));

    scope.set({ projectId: 'p-1', organizationId: 'o-1' });
    expect(state().entries).toHaveLength(1);

    scope.set({ projectId: 'p-2', organizationId: 'o-1' });
    expect(state()).toEqual({ projectId: 'p-2', entries: [], batchErrors: {} });
  });
});
