/**
 * Opening a Studio document through the shell (#694): Specs and Artifacts
 * open the documents they list, the upload panel the one it added. Its own
 * entry, `@constructor-studio/project-specs-shared/documents/open`: it brings
 * no stylesheet and no dictionary.
 */

import type { ChildMfeBridge } from '@gears-frontx/react';
import { requestOpenArtifact } from '@constructor-studio/mfe-shared';

/** A Studio document by its id, its title where a file has its path. */
export function requestOpenDocument(
  bridge: ChildMfeBridge | null,
  projectId: string,
  document: { id: string; title: string }
): void {
  requestOpenArtifact(bridge, projectId, {
    id: document.id,
    repository: '',
    path: document.title,
    kind: 'document',
  });
}
