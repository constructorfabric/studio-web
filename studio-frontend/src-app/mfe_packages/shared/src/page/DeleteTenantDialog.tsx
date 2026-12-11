/**
 * The confirmation before deleting a project, a workspace or an organization:
 * what goes and what stays, said in the body, and the name typed back before
 * the destructive button is enabled. The gear's refusal is shown in its own
 * words and the dialog stays open on one; it closes once the delete succeeds.
 * Every word is the caller's (each MFE keeps its own strings).
 */

import React, { useState } from 'react';
import {
  Button,
  Dialog,
  DialogContent,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  Input,
} from '@gears-frontx/ui-kit';
import { errorMessage } from '../errors/message';
import { refusalText } from '../errors/problemDetails';
import { confirmsName } from '../accounts/TenantRemovalApiService';
import styles from './DeleteTenantDialog.module.css';

export interface DeleteTenantDialogProps {
  open: boolean;
  title: string;
  /** What goes with it and what stays. */
  body: React.ReactNode;
  /** The name to type back. */
  name: string;
  /** "Type the name to confirm", in the caller's words. */
  typePrompt: string;
  confirmLabel: string;
  busyLabel: string;
  labels: { cancel: string; close: string };
  container?: React.RefObject<HTMLElement | null>;
  onConfirm: () => Promise<unknown>;
  onClose: () => void;
}

export const DeleteTenantDialog: React.FC<DeleteTenantDialogProps> = ({
  open,
  title,
  body,
  name,
  typePrompt,
  confirmLabel,
  busyLabel,
  labels,
  container,
  onConfirm,
  onClose,
}) => {
  const [typed, setTyped] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const confirmed = confirmsName(typed, name);

  const close = () => {
    if (busy) return;
    setTyped('');
    setError(null);
    onClose();
  };
  const confirm = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!confirmed || busy) return;
    setBusy(true);
    setError(null);
    try {
      await onConfirm();
      setBusy(false);
      setTyped('');
      onClose();
    } catch (e) {
      setError(refusalText(e) ?? errorMessage(e));
      setBusy(false);
    }
  };

  return (
    <Dialog open={open} onOpenChange={(next) => !next && close()}>
      {open && (
        <DialogContent container={container} closeLabel={labels.close} data-delete-tenant-dialog>
          <form className={styles.form} onSubmit={(e) => void confirm(e)}>
            <DialogHeader>
              <DialogTitle>{title}</DialogTitle>
            </DialogHeader>
            <div className={styles.body}>{body}</div>
            <label className={styles.field}>
              <span>{typePrompt}</span>
              <Input
                autoFocus
                autoComplete="off"
                spellCheck={false}
                value={typed}
                disabled={busy}
                onChange={(e) => setTyped(e.target.value)}
                data-delete-tenant-name
              />
            </label>
            {error && (
              <p role="alert" className={styles.error}>
                {error}
              </p>
            )}
            <DialogFooter>
              <Button type="button" variant="outline" disabled={busy} onClick={close}>
                {labels.cancel}
              </Button>
              <Button type="submit" variant="destructive" disabled={busy || !confirmed} data-delete-tenant-go>
                {busy ? busyLabel : confirmLabel}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      )}
    </Dialog>
  );
};

DeleteTenantDialog.displayName = 'DeleteTenantDialog';
