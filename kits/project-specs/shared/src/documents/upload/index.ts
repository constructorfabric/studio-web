/**
 * Upload documents: `.md` and `.txt` files added to a project as Studio
 * documents (studio-documents, the `project-specs` kit's gear), from the
 * frame's Sources and from the Artifacts and Specs tabs, wherever each is
 * drawn. Its own entry, `@constructor-studio/project-specs-shared/documents/upload`:
 * it brings a stylesheet and a dictionary.
 *
 * - `documentUploadSlice` and `initDocumentUploadEffects(dispatch, app, scope)`:
 *   `registerSlice(documentUploadSlice, (dispatch) => initDocumentUploadEffects(dispatch, app, scope))`
 *   in the realm's `init.ts`, with the realm's `ProjectScopeSource`.
 * - `UploadDocumentsButton` and `UploadPanel`, each given the tab's
 *   `section`; both draw nothing where `project-specs` is not installed.
 * - `useUploadToasts()`, once in the realm's root.
 * - `requestOpenArtifact`, `requestOpenDocument`: open a row, or the document
 *   an upload added, through the shell.
 *
 * The files and their progress are the realm's: an upload shows in the realm
 * that started it. What it added reaches every realm through the shared
 * documents read (`…/documents/read`).
 */

export {
  DOCUMENT_UPLOAD_SLICE_KEY,
  documentUploadSlice,
  uploadAdded,
  uploadAdding,
  uploadDismissed,
  uploadPicked,
  uploadProjectOpened,
  uploadRead,
  uploadRefused,
  uploadRemoved,
  uploadRetitled,
  uploadTyped,
  uploadTypedAll,
  type DocumentUploadState,
} from './uploadSlice';
export { initDocumentUploadEffects } from './uploadEffects';
export { requestDocumentsUpload } from './uploadActions';
export type { DocumentsUploadFinished, DocumentsUploadRequest } from './uploadEvents';
export {
  UPLOAD_ACCEPT,
  UPLOAD_LIMITS,
  isUploadSection,
  type UploadEntry,
  type UploadSection,
} from './documentUpload';
export { DOCUMENTS_KIT } from './documentsKit';
export { UploadDocumentsButton } from './UploadDocumentsButton';
export { UploadPanel } from './UploadPanel';
export { useUploadToasts } from './useUploadToasts';
export { useUploadText } from './uploadText';
export { requestOpenArtifact, requestOpenDocument, type OpenableArtifact } from './openArtifact';
