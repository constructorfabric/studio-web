/**
 * The upload button and panel of two tabs over one realm's store: each tab's
 * files, limit and dismissal are its own (`section`).
 */
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';

const { store } = vi.hoisted(() => {
  const listeners = new Set<() => void>();
  const store = {
    state: {} as Record<string, unknown>,
    /** The slice's reducer, set once it is imported. */
    reduce: (state: Record<string, unknown>, _action: unknown) => state,
    dispatch: (action: unknown) => {
      store.state = store.reduce(store.state, action);
      for (const listener of listeners) listener();
      return action;
    },
    subscribe: (listener: () => void) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
  return { store };
});

vi.mock('@gears-frontx/react', async (importOriginal) => {
  const { useSyncExternalStore } = await import('react');
  return {
    ...(await importOriginal<typeof import('@gears-frontx/react')>()),
    useAppSelector: (select: (state: unknown) => unknown) =>
      useSyncExternalStore(store.subscribe, () => select(store.state)),
    useAppDispatch: () => store.dispatch,
    apiRegistry: { getService: () => ({ types: () => ({ key: ['types'] }) }) },
    useApiQuery: () => ({ data: { items: [{ key: 'prd', name: 'PRD' }] }, isError: false }),
    useMfeBridge: () => null,
  };
});
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useScreenAvailability: () => ({ kit: () => true }),
  useWorkspace: () => ({ workspace: { id: 'w-1', name: 'Main' }, loading: false }),
}));
vi.mock('../useProjectDocuments', () => ({ useProjectDocuments: () => ({ documents: [] }) }));
vi.mock('./uploadText', () => {
  const t = Object.assign((key: string) => key, { count: (key: string, count: number) => `${key} ${count}` });
  return { useUploadText: () => ({ t, loading: false }) };
});

import { UploadDocumentsButton } from './UploadDocumentsButton';
import { UploadPanel } from './UploadPanel';
import { DOCUMENT_UPLOAD_SLICE_KEY, documentUploadSlice } from './uploadSlice';
import type { UploadSection } from './documentUpload';

store.reduce = (state, action) => ({
  ...state,
  [DOCUMENT_UPLOAD_SLICE_KEY]: documentUploadSlice.reducer(
    state[DOCUMENT_UPLOAD_SLICE_KEY] as never,
    action as never
  ),
});

/** One tab: its button and its panel, as Specs and Artifacts draw them. */
const Tab: React.FC<{ section: UploadSection }> = ({ section }) => (
  <div role="group" aria-label={section}>
    <UploadDocumentsButton projectId="p-1" section={section} />
    <UploadPanel projectId="p-1" projectName="Billing" section={section} />
  </div>
);

const tab = (section: UploadSection) => screen.getByRole('group', { name: section });

/** Picks files named `names` with the tab's button. */
async function pick(section: UploadSection, ...names: string[]) {
  const input = tab(section).querySelector('input[type="file"]') as HTMLInputElement;
  // jsdom's File has no arrayBuffer.
  const bytes = new TextEncoder().encode('# notes');
  const files = names.map((name) =>
    Object.assign(new File([bytes], name, { type: 'text/markdown' }), {
      arrayBuffer: () => Promise.resolve(bytes.buffer),
    })
  );
  await act(async () => {
    fireEvent.change(input, { target: { files } });
  });
}

const many = (count: number, prefix: string) => Array.from({ length: count }, (_, index) => `${prefix}-${index}.md`);

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  // The kit's scroll area asks for its viewport's animations, which jsdom does not keep.
  Element.prototype.getAnimations ??= () => [];
});

beforeEach(() => {
  store.state = {};
  store.dispatch({ type: '@@init' });
  render(
    <>
      <Tab section="specs" />
      <Tab section="artifacts" />
    </>
  );
});

describe("each tab's upload", () => {
  it('shows only the files picked in it', async () => {
    await pick('specs', 'a.md');
    expect(await within(tab('specs')).findByText('a.md')).toBeTruthy();
    expect(within(tab('artifacts')).queryByRole('region')).toBeNull();

    await pick('artifacts', 'b.md');
    expect(await within(tab('artifacts')).findByText('b.md')).toBeTruthy();
    expect(within(tab('artifacts')).queryByText('a.md')).toBeNull();
    expect(within(tab('specs')).queryByText('b.md')).toBeNull();
  });

  it('counts only its own files against the limit', async () => {
    await pick('specs', ...many(20, 'spec'));
    await pick('artifacts', 'b.md');
    expect(await within(tab('artifacts')).findByText('b.md')).toBeTruthy();
    expect(within(tab('artifacts')).queryByText('batch_too_many')).toBeNull();

    await pick('specs', 'one-more.md');
    expect(within(tab('specs')).getByText('batch_too_many')).toBeTruthy();
    expect(within(tab('artifacts')).queryByText('batch_too_many')).toBeNull();
  });

  it("is dismissed alone: the other tab's files stay", async () => {
    await pick('artifacts', 'b.md');
    await pick('specs', ...many(21, 'spec'));
    expect(within(tab('specs')).getByText('batch_too_many')).toBeTruthy();

    fireEvent.click(within(tab('specs')).getByRole('button', { name: 'dismiss' }));

    await waitFor(() => expect(within(tab('specs')).queryByRole('region')).toBeNull());
    expect(within(tab('artifacts')).getByText('b.md')).toBeTruthy();
  });
});
