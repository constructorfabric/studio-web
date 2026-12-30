// @vitest-environment node
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { listDocuments, createDocument, invalidate } = vi.hoisted(() => ({
  /** The project's documents, read before a batch is sent. */
  listDocuments: vi.fn(),
  /** One POST per row, with its body. */
  createDocument: vi.fn(),
  invalidate: vi.fn(),
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => ({ createDocument: () => ({ fetch: createDocument }) }) },
  invalidateQueryCacheForApp: invalidate,
}));
vi.mock('../useProjectDocuments', () => ({
  projectDocumentsQuery: (workspaceId: string, projectId: string) => ({
    key: ['studio-documents', 'project-documents', workspaceId, projectId],
    fetch: listDocuments,
  }),
}));

import { eventBus, type AppDispatch, type FrontXApp } from '@gears-frontx/react';
import { createProjectScope } from '@constructor-studio/mfe-shared';
import { initDocumentUploadEffects } from './uploadEffects';
import { DOCUMENT_UPLOAD_SLICE_KEY, documentUploadSlice, uploadPicked, type DocumentUploadState } from './uploadSlice';
import { pickedEntry, type UploadEntry } from './documentUpload';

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

/**
 * A row's id in this test: every realm's effects stay subscribed to the one
 * eventBus, so an id an earlier test used would be sent by its realm again.
 */
let batch = 0;
const id = (name: string) => `${name}-${batch}`;

/** A row ready to send: read, typed. */
const row = (name: string, title: string, overrides: Partial<UploadEntry> = {}): UploadEntry => ({
  ...pickedEntry(id(name), 'specs', { name: `${title}.md`, size: 4 }),
  title,
  typeKey: 'prd',
  content: '# hi',
  status: 'ready',
  ...overrides,
});

/** Sends `rows` from a realm on p-1; what the realm did, and what it told the others. */
async function sent(rows: UploadEntry[]) {
  const sender = realm('p-1');
  sender.dispatch(uploadPicked({ section: 'specs', entries: rows, batchError: null }));
  sender.dispatch.mockClear();
  const finished: unknown[] = [];
  const changed: unknown[] = [];
  const stops = [
    eventBus.on('mfe/documents/upload-finished', (payload) => finished.push(payload)),
    eventBus.on('mfe/projects/specs-changed', (payload) => changed.push(payload)),
  ];
  eventBus.emit('mfe/documents/upload-requested', {
    projectId: 'p-1',
    project: 'Billing',
    workspaceId: 'w-1',
    ids: rows.map((entry) => entry.id),
  });
  await vi.waitFor(() => expect(finished).toHaveLength(1));
  for (const stop of stops) stop.unsubscribe();
  const actions = sender.dispatch.mock.calls.map(([action]) => action as { type: string; payload?: unknown });
  return {
    finished: finished[0],
    changed,
    of: (type: string) => actions.filter((action) => action.type.endsWith(`/${type}`)).map((action) => action.payload),
    state: sender.state,
  };
}

let created = 0;
beforeEach(() => {
  batch += 1;
  created = 0;
  listDocuments.mockReset().mockResolvedValue([{ title: 'Old notes' }]);
  createDocument.mockReset().mockImplementation((body: { title: string }) => {
    created += 1;
    return Promise.resolve({ id: `doc-${created}`, title: body.title });
  });
  invalidate.mockReset().mockResolvedValue(undefined);
});

describe('a batch sent', () => {
  it('sends its rows one after another, and refuses as taken a name an earlier row of it took', async () => {
    // Both were refused before: neither holds its name in the panel, so only the sending can tell.
    const refused = { status: 'error', problem: 'refused' } as const;
    const result = await sent([row('a', 'Payments PRD', refused), row('b', 'payments prd', refused)]);

    expect(createDocument.mock.calls.map(([body]) => body)).toEqual([
      { type_key: 'prd', title: 'Payments PRD', content: '# hi' },
    ]);
    expect(result.of('uploadAdding')).toEqual([[id('a'), id('b')]]);
    expect(result.of('uploadAdded')).toEqual([{ id: id('a'), documentId: 'doc-1' }]);
    expect(result.of('uploadRefused')).toEqual([{ id: id('b'), problem: 'taken' }]);
    expect(result.finished).toEqual({ projectId: 'p-1', project: 'Billing', added: 1, refused: 1 });
    expect(result.changed).toEqual([{ projectId: 'p-1' }]);
    expect(invalidate).toHaveBeenCalledTimes(1);
  });

  it('refuses a row with the words the server gave, and counts it among the refused', async () => {
    createDocument.mockRejectedValueOnce({ response: { status: 409, data: { detail: 'The title is taken.' } } });
    const result = await sent([row('a', 'Payments PRD'), row('b', 'Billing API')]);

    expect(result.of('uploadRefused')).toEqual([{ id: id('a'), problem: 'refused', message: 'The title is taken.' }]);
    expect(result.of('uploadAdded')).toEqual([{ id: id('b'), documentId: 'doc-1' }]);
    expect(result.finished).toMatchObject({ added: 1, refused: 1 });
  });

  it("refuses every row, and sends none, when the project's documents cannot be read", async () => {
    vi.spyOn(console, 'warn').mockImplementation(() => {});
    listDocuments.mockRejectedValueOnce(new Error('503'));
    const result = await sent([row('a', 'Payments PRD'), row('b', 'Billing API')]);

    expect(createDocument).not.toHaveBeenCalled();
    expect(result.of('uploadRefused')).toEqual([
      { id: id('a'), problem: 'refused' },
      { id: id('b'), problem: 'refused' },
    ]);
    expect(result.finished).toMatchObject({ added: 0, refused: 2 });
    expect(result.changed).toEqual([]);
    expect(invalidate).not.toHaveBeenCalled();
  });

  it('waits for the batch before it to finish before it reads the names and sends', async () => {
    const sender = realm('p-1');
    sender.dispatch(
      uploadPicked({ section: 'specs', entries: [row('a', 'Payments PRD'), row('b', 'Billing API')], batchError: null })
    );
    let answer = (_document: { id: string; title: string }) => {};
    createDocument.mockImplementationOnce(() => new Promise((resolve) => (answer = resolve)));
    const finished: unknown[] = [];
    const stop = eventBus.on('mfe/documents/upload-finished', (payload) => finished.push(payload));
    const request = { projectId: 'p-1', project: 'Billing', workspaceId: 'w-1' };

    eventBus.emit('mfe/documents/upload-requested', { ...request, ids: [id('a')] });
    eventBus.emit('mfe/documents/upload-requested', { ...request, ids: [id('b')] });
    await vi.waitFor(() => expect(createDocument).toHaveBeenCalledTimes(1));
    expect(listDocuments).toHaveBeenCalledTimes(1);

    answer({ id: 'doc-a', title: 'Payments PRD' });
    await vi.waitFor(() => expect(finished).toHaveLength(2));
    stop.unsubscribe();
    expect(listDocuments).toHaveBeenCalledTimes(2);
    expect(createDocument.mock.calls.map(([body]) => (body as { title: string }).title)).toEqual([
      'Payments PRD',
      'Billing API',
    ]);
  });

  it('sends nothing for a name the project already has, and reads the list again, which was behind', async () => {
    const result = await sent([row('a', 'old notes')]);

    expect(createDocument).not.toHaveBeenCalled();
    expect(result.of('uploadRefused')).toEqual([{ id: id('a'), problem: 'taken' }]);
    expect(result.changed).toEqual([]);
    expect(invalidate).toHaveBeenCalledTimes(1);
  });
});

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
