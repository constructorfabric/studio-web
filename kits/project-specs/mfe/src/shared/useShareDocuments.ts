/**
 * Shares the project's own documents (the files uploaded to it) with a list
 * another kit draws of the project's files (`useShareProjectDocuments`,
 * mfe-shared), while the kit's part of that list is mounted: their titles and
 * dates, and opening one in the editor.
 */

import { useCallback, useMemo } from 'react';
import { useMfeBridge } from '@gears-frontx/react';
import { useShareProjectDocuments, type ProjectDocumentsShare, type SharedDocument } from '@constructor-studio/mfe-shared';
import { requestOpenDocument } from '@constructor-studio/project-specs-shared/documents/open';
import { useProjectDocuments } from '@constructor-studio/project-specs-shared/documents/read';

export function useShareDocuments(projectId: string, workspaceId: string | null): void {
  const bridge = useMfeBridge();
  const studio = useProjectDocuments(workspaceId, projectId);
  const open = useCallback(
    (document: SharedDocument) => requestOpenDocument(bridge, projectId, { id: document.id, title: document.title }),
    [bridge, projectId]
  );
  const share = useMemo<ProjectDocumentsShare>(
    () => ({
      documents: studio.own.map((document) => ({
        id: document.id,
        title: document.title,
        updatedAt: document.updated_at,
      })),
      loading: studio.loading,
      open,
    }),
    [studio.own, studio.loading, open]
  );
  useShareProjectDocuments(projectId, share);
}
