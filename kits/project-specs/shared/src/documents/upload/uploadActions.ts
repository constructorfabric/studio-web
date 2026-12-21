import { eventBus } from '@gears-frontx/react';
import type { DocumentsUploadRequest } from './uploadEvents';
import './uploadEvents';

export function requestDocumentsUpload(request: DocumentsUploadRequest): void {
  eventBus.emit('mfe/documents/upload-requested', request);
}
