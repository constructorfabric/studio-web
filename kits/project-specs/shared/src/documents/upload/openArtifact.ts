/**
 * Opening what a project's tabs list, through the shell: an artifact-gear
 * node, or a Studio document (#694). The upload panel opens the document it
 * added; Artifacts and Specs open their rows.
 */

import { FRONTX_SCREEN_DOMAIN, type ChildMfeBridge } from '@gears-frontx/react';
import { sendToHost, STUDIO_ACTION_ARTIFACT_OPEN, type StudioArtifactKind } from '@constructor-studio/mfe-shared';

/** What the shell opens: an artifact-gear node, or a Studio document. */
export interface OpenableArtifact {
  id: string;
  repository: string;
  path: string;
  /** Nothing opens without one. */
  kind: StudioArtifactKind | null;
}

// @cpt-dod:cpt-studiofrontend-dod-project-artifacts-open-request:p1
export function requestOpenArtifact(
  bridge: ChildMfeBridge | null,
  projectId: string,
  row: OpenableArtifact
): void {
  if (row.kind === null) return;
  sendToHost(bridge, {
    type: STUDIO_ACTION_ARTIFACT_OPEN,
    target: FRONTX_SCREEN_DOMAIN,
    payload: {
      projectId,
      artifactId: row.id,
      repository: row.repository,
      path: row.path,
      kind: row.kind,
    },
  });
}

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
