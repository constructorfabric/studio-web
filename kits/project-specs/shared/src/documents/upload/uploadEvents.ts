/**
 * Upload documents' events, on the realm's eventBus: the panel asks, the
 * realm's effects send, and its toasts say how it went.
 */

import '@gears-frontx/react';

export interface DocumentsUploadRequest {
  projectId: string;
  project: string;
  workspaceId: string;
  /** The panel's rows to send, in order. */
  ids: string[];
}

export interface DocumentsUploadFinished {
  projectId: string;
  project: string;
  added: number;
  refused: number;
}

declare module '@gears-frontx/react' {
  interface EventPayloadMap {
    'mfe/documents/upload-requested': DocumentsUploadRequest;
    'mfe/documents/upload-finished': DocumentsUploadFinished;
    /**
     * The project's specs changed: the Specs list reads them again, in the
     * realm that holds it. The Specs list's own events declare it too.
     */
    'mfe/projects/specs-changed': { projectId: string };
  }
}
