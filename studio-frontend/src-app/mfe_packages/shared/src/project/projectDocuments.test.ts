import { act, renderHook } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import {
  projectDocumentsOf,
  shareProjectDocuments,
  useSharedProjectDocuments,
  useShareProjectDocuments,
  withdrawProjectDocuments,
  type ProjectDocumentsShare,
} from './projectDocuments';

const share = (): ProjectDocumentsShare => ({
  documents: [{ id: 'd-1', title: 'Brief', updatedAt: '2026-12-01T00:00:00Z' }],
  loading: false,
  open: vi.fn(),
});

describe("a project's shared documents", () => {
  it('are the last share for the project, until that one is withdrawn', () => {
    const first = share();
    const second = share();
    shareProjectDocuments('p-1', first);
    shareProjectDocuments('p-1', second);
    withdrawProjectDocuments('p-1', first);
    expect(projectDocumentsOf('p-1')).toBe(second);
    withdrawProjectDocuments('p-1', second);
    expect(projectDocumentsOf('p-1')).toBeNull();
  });

  it('reach a reader in another realm, and go when the sharer unmounts', () => {
    const reader = renderHook(() => useSharedProjectDocuments('p-2'));
    expect(reader.result.current).toBeNull();
    const shared = share();
    let sharer: ReturnType<typeof renderHook> | null = null;
    act(() => {
      sharer = renderHook(() => useShareProjectDocuments('p-2', shared));
    });
    expect(reader.result.current).toBe(shared);
    act(() => sharer?.unmount());
    expect(reader.result.current).toBeNull();
  });
});
