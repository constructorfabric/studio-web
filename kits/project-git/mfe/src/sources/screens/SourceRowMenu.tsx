// @cpt-dod:cpt-studiofrontend-dod-project-sources-menu:p1
import React, { useState } from 'react';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@gears-frontx/ui-kit';
import { ExternalLink, MoreHorizontal, RefreshCw } from 'lucide-react';
import { useSourcesText } from '../../i18n';
import type { SourcesTableRow } from '../model/sourceRows';
import type { SourceFactColumn } from '@constructor-studio/mfe-shared';
import {
  sourceRowMenu,
  factRowMenu,
  type SourceMenuItem,
  type SyncDisabled,
} from '../model/sourceRowMenu';
import type { SourceRowActions } from '../hooks/useSourceRowActions';
import { BranchDialog } from './BranchDialog';
import styles from './SourceRowMenu.module.css';

export interface SourceRowMenuProps {
  row: SourcesTableRow;
  actions: SourceRowActions;
  /** What other kits know of the sources: those that open what came out of one add an item. */
  facts?: readonly SourceFactColumn[];
  container?: HTMLElement | null;
}

export const SourceRowMenu: React.FC<SourceRowMenuProps> = ({ row, actions, facts = [], container }) => {
  const t = useSourcesText();
  const [confirming, setConfirming] = useState(false);
  const [branching, setBranching] = useState(false);
  const detaching = actions.detaching.has(row.id);

  const disabledTitle = (disabled: SyncDisabled): string => {
    switch (disabled.reason) {
      case 'cancelling':
        return t('sync_cancelling');
      case 'requesting':
        return t('sync_requesting');
      case 'not_connected':
        return t('sync_not_connected');
      case 'unavailable':
        return t('sync_unavailable', { provider: actions.providerName(disabled.provider) });
      case 'connections_unread':
        return t('sync_connections_unread');
    }
  };

  const item = (entry: SourceMenuItem): React.ReactNode => {
    switch (entry.kind) {
      case 'cancel_sync':
        return (
          row.kind === 'repository' && (
            <DropdownMenuItem
              key="sync"
              className={styles.item}
              disabled={entry.disabled !== null}
              title={entry.disabled ? disabledTitle(entry.disabled) : undefined}
              onClick={() => actions.cancelSync(row)}
            >
              {t('menu_cancel_sync')}
            </DropdownMenuItem>
          )
        );
      case 'sync_now':
        return (
          row.kind === 'repository' && (
            <DropdownMenuItem
              key="sync"
              className={styles.item}
              disabled={entry.disabled !== null}
              title={entry.disabled ? disabledTitle(entry.disabled) : undefined}
              onClick={() => actions.syncNow(row, entry.retry)}
            >
              <RefreshCw />
              {t('menu_sync_now')}
            </DropdownMenuItem>
          )
        );
      case 'open_facts': {
        const open = facts.find((column) => column.id === entry.columnId)?.open;
        return (
          row.kind === 'repository' &&
          open && (
            <DropdownMenuItem key={`facts-${entry.columnId}`} onClick={() => open.source(row.fullPath)}>
              {open.label}
            </DropdownMenuItem>
          )
        );
      }
      case 'open_fact_row': {
        const open = row.kind === 'fact' ? row.row.open : null;
        return (
          open && (
            <DropdownMenuItem key="fact-row" onClick={open.run}>
              {open.label}
            </DropdownMenuItem>
          )
        );
      }
      case 'open_in':
        return (
          <DropdownMenuItem
            key="open-in"
            onClick={() => window.open(entry.url, '_blank', 'noopener,noreferrer')}
          >
            <ExternalLink />
            {t('menu_open_in', { provider: actions.providerName(entry.provider) })}
          </DropdownMenuItem>
        );
      case 'change_branch':
        return (
          row.kind === 'repository' && (
            <DropdownMenuItem key="branch" onClick={() => setBranching(true)} data-source-change-branch>
              {t('menu_change_branch')}
            </DropdownMenuItem>
          )
        );
      case 'disconnect':
        return (
          <React.Fragment key="disconnect">
            <DropdownMenuSeparator />
            {entry.disabled || row.kind !== 'repository' ? (
              <DropdownMenuItem
                className={styles.item}
                disabled
                title={t('menu_disconnect_unavailable')}
              >
                {t('menu_disconnect')}
              </DropdownMenuItem>
            ) : (
              <DropdownMenuItem
                className={styles.item}
                disabled={detaching}
                onClick={() => setConfirming(true)}
              >
                {detaching ? t('menu_detaching') : t('menu_disconnect')}
              </DropdownMenuItem>
            )}
          </React.Fragment>
        );
    }
  };

  return (
    <>
    <DropdownMenu>
      <DropdownMenuTrigger
        render={
          <Button
            variant="ghost"
            size="sm"
            className={styles.actionsButton}
            aria-label={t('row_actions', {
              name: row.kind === 'fact' ? row.row.name : row.name,
            })}
            icon={<MoreHorizontal size={16} strokeWidth={1.5} />}
          />
        }
      />
      <DropdownMenuContent align="end" container={container ?? undefined}>
        {(row.kind === 'fact'
          ? factRowMenu(!!row.row.open)
          : sourceRowMenu(
              row,
              actions.connectionsRead,
              facts.flatMap((column) => (column.open ? [column.id] : []))
            )
        ).map(item)}
      </DropdownMenuContent>
    </DropdownMenu>
    {row.kind === 'repository' && branching && (
      <BranchDialog
        row={row}
        container={container}
        onSave={(branch) => actions.changeBranch(row, branch)}
        onClose={() => setBranching(false)}
      />
    )}
    {row.kind === 'repository' && (
      <AlertDialog open={confirming} onOpenChange={setConfirming}>
        <AlertDialogContent container={container ?? undefined}>
          <AlertDialogHeader>
            <AlertDialogTitle>{t('detach_title', { name: row.name })}</AlertDialogTitle>
            <AlertDialogDescription>{t('detach_body', { name: row.fullPath })}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t('detach_cancel')}</AlertDialogCancel>
            <AlertDialogAction
              onClick={() => {
                setConfirming(false);
                actions.detach(row);
              }}
            >
              {t('detach_confirm')}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    )}
    </>
  );
};

SourceRowMenu.displayName = 'SourceRowMenu';
