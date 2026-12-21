import React, { useEffect, useRef } from 'react';
import { Upload } from 'lucide-react';
import { useAppDispatch, useAppSelector } from '@gears-frontx/react';
import { Button } from '@gears-frontx/ui-kit';
import { useScreenAvailability } from '../../host/screens';
import { useWorkspace } from '../../host/workspace';
import { useEverLoaded } from '../../i18n/screenTranslations';
import { useProjectDocuments } from '../useProjectDocuments';
import {
  UPLOAD_ACCEPT,
  batchProblem,
  decodeUploadText,
  pickedEntry,
  type UploadRead,
  type UploadSection,
} from './documentUpload';
import { DOCUMENTS_KIT } from './documentsKit';
import { DOCUMENT_UPLOAD_SLICE_KEY, uploadPicked, uploadRead } from './uploadSlice';
import { useUploadText } from './uploadText';

function readFile(file: File): Promise<UploadRead> {
  return file.arrayBuffer().then(
    (bytes) => decodeUploadText(bytes, file.size),
    (): UploadRead => ({ problem: 'read' })
  );
}

/**
 * Upload documents: picks `.md` and `.txt` files into the panel of `section`,
 * where each gets its type before it is sent. Nothing shows where the
 * documents' kit (`project-specs`) is not installed: the documents are its
 * gear's.
 */
export const UploadDocumentsButton: React.FC<{ projectId: string; section: UploadSection }> = ({
  projectId,
  section,
}) => {
  const { t, loading } = useUploadText();
  const everLoaded = useEverLoaded(!loading);
  const installed = useScreenAvailability().kit(DOCUMENTS_KIT);
  const { workspace } = useWorkspace();
  const dispatch = useAppDispatch();
  const entries = useAppSelector((state) => state[DOCUMENT_UPLOAD_SLICE_KEY].entries);
  const { documents } = useProjectDocuments(workspace?.id ?? null, projectId);
  const input = useRef<HTMLInputElement>(null);

  const titles = useRef<string[]>([]);
  useEffect(() => {
    titles.current = documents.map((document) => document.title);
  }, [documents]);

  if (!everLoaded || !installed || !workspace) return null;

  const pick = (files: File[]): void => {
    if (files.length === 0) return;
    const refused = batchProblem(
      entries.filter((entry) => entry.section === section),
      files
    );
    if (refused) {
      dispatch(uploadPicked({ section, entries: [], batchError: refused }));
      return;
    }
    const picked = files.map((file) => ({
      file,
      entry: pickedEntry(crypto.randomUUID(), section, file),
    }));
    dispatch(uploadPicked({ section, entries: picked.map(({ entry }) => entry), batchError: null }));
    for (const { file, entry } of picked) {
      if (entry.status !== 'reading') continue;
      void readFile(file).then((read) =>
        dispatch(uploadRead({ id: entry.id, read, existingTitles: titles.current }))
      );
    }
  };

  const onFilesChosen = (event: React.ChangeEvent<HTMLInputElement>): void => {
    const files = Array.from(event.target.files ?? []);
    // The same file picked again is a change too.
    event.target.value = '';
    pick(files);
  };

  return (
    <>
      <Button variant="outline" size="sm" icon={<Upload />} onClick={() => input.current?.click()}>
        {t('button')}
      </Button>
      <input
        ref={input}
        type="file"
        multiple
        hidden
        accept={UPLOAD_ACCEPT}
        onChange={onFilesChosen}
      />
    </>
  );
};

UploadDocumentsButton.displayName = 'UploadDocumentsButton';
