/**
 * The Artifacts header's one button: Upload documents (mfe-shared's), drawn
 * only where the documents' kit (`project-specs`) is installed. It was the
 * project frame's (projects-mfe `ProjectScreen`), carried over with the tab.
 */

import React from 'react';
import { UploadDocumentsButton } from '@constructor-studio/project-specs-shared/documents/upload';

export const ArtifactsActions: React.FC<{ projectId: string }> = ({ projectId }) => (
  <UploadDocumentsButton projectId={projectId} section="artifacts" />
);

ArtifactsActions.displayName = 'ArtifactsActions';
