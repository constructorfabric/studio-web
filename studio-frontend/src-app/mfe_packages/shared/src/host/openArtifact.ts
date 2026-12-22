/**
 * Opening what a project's tabs list, through the shell
 * (`STUDIO_ACTION_ARTIFACT_OPEN`): an artifact-gear node, or anything else a
 * kit names a kind for. Artifacts and Specs open their rows with it, and a
 * kit's tab that only lists rows needs nothing more.
 */

import { FRONTX_SCREEN_DOMAIN, type ChildMfeBridge } from '@gears-frontx/react';
import { sendToHost, STUDIO_ACTION_ARTIFACT_OPEN, type StudioArtifactKind } from './hostActions';

/** What the shell opens: the artifact, where it sits, and its kind. */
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
