import { renderHook } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

const { openDocument, bridge } = vi.hoisted(() => ({ openDocument: vi.fn(), bridge: { id: 'bridge' } }));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useMfeBridge: () => bridge,
}));
vi.mock('@constructor-studio/project-specs-shared/documents/open', () => ({ requestOpenDocument: openDocument }));
vi.mock('@constructor-studio/project-specs-shared/documents/read', () => ({
  useProjectDocuments: () => ({
    documents: [],
    own: [
      {
        id: 'd-1',
        type_key: 'prd',
        title: 'Brief',
        inherited: false,
        created_at: '2026-12-01T00:00:00Z',
        updated_at: '2026-12-02T00:00:00Z',
      },
    ],
    loading: false,
    failed: false,
  }),
}));

import { projectDocumentsOf } from '@constructor-studio/mfe-shared';
import { useShareDocuments } from './useShareDocuments';

describe("the project's own documents, shared with another kit's list", () => {
  it('are shared while mounted, open in the editor, and are withdrawn after', () => {
    const { unmount } = renderHook(() => useShareDocuments('p-1', 'w-1'));
    const share = projectDocumentsOf('p-1');
    expect(share?.documents).toEqual([{ id: 'd-1', title: 'Brief', updatedAt: '2026-12-02T00:00:00Z' }]);
    expect(share?.loading).toBe(false);

    share?.open({ id: 'd-1', title: 'Brief', updatedAt: '' });
    expect(openDocument).toHaveBeenCalledWith(bridge, 'p-1', { id: 'd-1', title: 'Brief' });

    unmount();
    expect(projectDocumentsOf('p-1')).toBeNull();
  });
});
