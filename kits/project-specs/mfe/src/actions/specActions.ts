import type { ChildMfeBridge } from '@gears-frontx/react';
import { requestOpenArtifact } from '@constructor-studio/mfe-shared';
import { requestOpenDocument } from '@constructor-studio/project-specs-shared/documents/open';
import type { SpecRow } from '../model/specRows';

/** A spec opens as what it is: a repository file by its node, a Studio document by its id. */
export function requestOpenSpec(bridge: ChildMfeBridge | null, projectId: string, row: SpecRow): void {
  const { open } = row;
  if (!open) return;
  if (open.kind === 'file') {
    requestOpenArtifact(bridge, projectId, {
      id: open.nodeId,
      repository: open.repository,
      path: open.path,
      kind: 'file',
    });
  } else {
    requestOpenDocument(bridge, projectId, { id: open.documentId, title: row.name });
  }
}
