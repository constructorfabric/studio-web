import { useEffect } from 'react';
import { eventBus } from '@gears-frontx/react';
import { useNotify } from '@constructor-studio/mfe-shared';
import { useUploadText } from './uploadText';
import './uploadEvents';

/**
 * Says how an upload asked in this realm went. A realm hears only its own
 * eventBus: an upload's toasts show where it was started.
 */
export function useUploadToasts(): void {
  const { t } = useUploadText();
  const notify = useNotify();

  useEffect(() => {
    const finished = eventBus.on(
      'mfe/documents/upload-finished',
      ({ project, added, refused }) => {
        if (added > 0) {
          const text = t.count('toast_added', added, { project });
          notify({ kind: 'success', text });
        }
        if (refused > 0) {
          const text = t.count('toast_refused', refused, { project });
          notify({ kind: 'error', text });
        }
      }
    );
    return () => finished.unsubscribe();
  }, [notify, t]);
}
