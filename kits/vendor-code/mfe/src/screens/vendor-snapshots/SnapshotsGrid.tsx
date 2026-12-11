/**
 * The snapshots an organization published, on the portal's grid (#1135):
 * search, header sort, pages of 25/50/100 read from the server, the list's own
 * empty state across the width. Columns: When, Source (repo@ref), Company /
 * repository (a link into the company's Git), Commit (branch), By, Status.
 * While a snapshot is still being published the grid is read again.
 */

import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, useDataGrid, type DataGridLoadContext, type DataGridTableColumn } from '@gears-frontx/ui-kit';
import { agoText, usePollWhileVisible, useScreenLanguage } from '@constructor-studio/mfe-shared';
import {
  GridClearFilters,
  GridEmpty,
  GridFailed,
  ListGrid,
  NoData,
  createGridCells,
} from '@constructor-studio/mfe-shared/grid';
import { VendorCodeApiService } from '../../api/VendorCodeApiService';
import { UNSORTABLE, anyRunning, loadSnapshots, type SnapshotRow } from '../../model/list';
import { repositoryUrl, shortCommit, statusVariant } from '../../model/snapshots';
import type { Text } from './text';
import styles from './VendorSnapshotsScreen.module.css';

/** How often the list is read again while a snapshot is still being published. */
export const LIST_POLL_MS = 5000;

interface SnapshotCells {
  t: Text;
  /** The caller's subject id: their own rows say "You". */
  me: string | null;
  orgName: (id: string, company?: string | null) => string;
  /** The web address of a row's company repository, when its connection is known. */
  link: (row: SnapshotRow) => string | null;
}

const [CellsProvider, useCells] = createGridCells<SnapshotCells>('VendorSnapshots');

const WhenCell: React.FC<{ item: SnapshotRow }> = ({ item }) => {
  const { t } = useCells();
  const language = useScreenLanguage();
  return (
    <span title={new Date(item.created_at).toLocaleString(language)} data-snapshot={item.run_id}>
      {t('ago', { ago: agoText(item.created_at, undefined, language) ?? item.created_at })}
    </span>
  );
};

const SourceCell: React.FC<{ item: SnapshotRow }> = ({ item }) => (
  <code className={styles.code}>
    {item.source_repository}@{item.git_ref}
  </code>
);

const TargetCell: React.FC<{ item: SnapshotRow }> = ({ item }) => {
  const { orgName, link } = useCells();
  const href = link(item);
  return (
    <span className={styles.cellStack}>
      <span>{orgName(item.target_tenant, item.company)}</span>
      {href ? (
        <a href={href} target="_blank" rel="noreferrer" className={styles.link} data-snapshot-repository-link>
          <code className={styles.code}>{item.target_repository}</code>
        </a>
      ) : (
        <code className={styles.code}>{item.target_repository}</code>
      )}
    </span>
  );
};

const CommitCell: React.FC<{ item: SnapshotRow }> = ({ item }) => {
  const { t } = useCells();
  if (!item.commit) return <NoData label={t('no_commit')} />;
  return (
    <code className={styles.code} title={item.commit}>
      {shortCommit(item.commit)}
      {item.branch ? ` (${item.branch})` : ''}
    </code>
  );
};

const ByCell: React.FC<{ item: SnapshotRow }> = ({ item }) => {
  const { t, me } = useCells();
  return <span>{item.requested_by === me ? t('you') : item.requested_by.slice(0, 8)}</span>;
};

const StatusCell: React.FC<{ item: SnapshotRow }> = ({ item }) => {
  const { t } = useCells();
  return (
    <span className={styles.cellStack}>
      <span>
        <Badge variant={statusVariant(item.status)} title={item.error ?? item.progress ?? undefined}>
          {t(`status_${item.status}`)}
        </Badge>
      </span>
      {item.status === 'failed' && item.error && <span className={styles.rowError}>{item.error}</span>}
      {item.status === 'running' && item.progress && <span className={styles.muted}>{item.progress}</span>}
      {item.already_published && <span className={styles.muted}>{t('already_published')}</span>}
    </span>
  );
};

/** A fork glyph, lucide's `git-fork` drawn inline: the kit has no icon dependency of its own. */
const ForkIcon: React.FC = () => (
  <svg
    viewBox="0 0 24 24"
    width="24"
    height="24"
    fill="none"
    stroke="currentColor"
    strokeWidth="2"
    strokeLinecap="round"
    strokeLinejoin="round"
    aria-hidden="true"
  >
    <circle cx="12" cy="18" r="3" />
    <circle cx="6" cy="6" r="3" />
    <circle cx="18" cy="6" r="3" />
    <path d="M18 9v2c0 .6-.4 1-1 1H7c-.6 0-1-.4-1-1V9" />
    <path d="M12 12v3" />
  </svg>
);

const SnapshotsEmpty: React.FC = () => {
  const { t } = useCells();
  return (
    <GridEmpty
      icon={<ForkIcon />}
      title={t('empty_title')}
      note={t('empty_hint')}
      noMatches={t('empty_no_match')}
      noMatchesActions={<GridClearFilters label={t('clear_search')} />}
    />
  );
};

/** Hands the grid's `triggerLoad` out, for a read from outside the grid (polling, a publish). */
const TriggerBridge: React.FC<{ triggerRef: React.MutableRefObject<(() => void) | null> }> = ({ triggerRef }) => {
  const grid = useDataGrid();
  useEffect(() => {
    triggerRef.current = () => void grid.triggerLoad();
    return () => {
      triggerRef.current = null;
    };
  }, [grid, triggerRef]);
  return null;
};

export interface SnapshotsGridProps {
  orgId: string;
  t: Text;
  me: string | null;
  orgName: (id: string, company?: string | null) => string;
  /** Set to a function that reads the list again (after a publish). */
  reloadRef: React.MutableRefObject<(() => void) | null>;
}

export const SnapshotsGrid: React.FC<SnapshotsGridProps> = ({ orgId, t, me, orgName, reloadRef }) => {
  const api = apiRegistry.getService(VendorCodeApiService);
  const [failed, setFailed] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [running, setRunning] = useState(false);
  /** Each company organization's Git connections, by id: their base URL makes a row's link. */
  const [bases, setBases] = useState<ReadonlyMap<string, string>>(new Map());
  const asked = useRef(new Set<string>());

  // The company organizations a page names, read once each for their connections.
  const readConnections = useCallback(
    (rows: readonly SnapshotRow[]) => {
      for (const tenantId of new Set(rows.map((r) => r.target_tenant))) {
        if (asked.current.has(tenantId)) continue;
        asked.current.add(tenantId);
        api
          .connections({ tenantId })
          .fetch()
          .then((list) =>
            setBases((prev) => {
              const next = new Map(prev);
              for (const c of list?.items ?? []) next.set(c.id, c.base_url);
              return next;
            })
          )
          // Not readable: the row shows the repository without a link.
          .catch(() => undefined);
      }
    },
    [api]
  );

  const load = useCallback(
    async (context: DataGridLoadContext) => {
      try {
        const page = await loadSnapshots(context, (offset, limit) =>
          api.snapshots({ tenantId: orgId, offset, limit }).fetch({ staleTime: 0 })
        );
        setFailed(null);
        setRunning(anyRunning(page.results));
        readConnections(page.results);
        return page;
      } catch (e) {
        if (context.signal?.aborted) throw e;
        setFailed(e instanceof Error ? e.message : String(e));
        return { results: [], total: 0 };
      }
    },
    [api, orgId, readConnections]
  );

  const triggerRef = useRef<(() => void) | null>(null);
  useEffect(() => {
    reloadRef.current = () => triggerRef.current?.();
    return () => {
      reloadRef.current = null;
    };
  }, [reloadRef]);
  usePollWhileVisible(() => triggerRef.current?.(), LIST_POLL_MS, running);

  const columns = useMemo<DataGridTableColumn<SnapshotRow>[]>(
    () => [
      { id: 'when', label: t('col_when'), component: WhenCell, width: 120 },
      { id: 'source', label: t('col_source'), component: SourceCell },
      { id: 'target', label: t('col_target'), component: TargetCell },
      { id: 'commit', label: t('col_commit'), component: CommitCell, width: 160 },
      { id: 'by', label: t('col_by'), component: ByCell, width: 96 },
      { id: 'status', label: t('col_status'), component: StatusCell, width: 200 },
    ],
    [t]
  );
  const cells = useMemo<SnapshotCells>(
    () => ({
      t,
      me,
      orgName,
      link: (row) => {
        const base = bases.get(row.target_connection_id);
        return base ? repositoryUrl(base, row.target_repository) : null;
      },
    }),
    [t, me, orgName, bases]
  );

  if (failed) {
    return (
      <GridFailed
        message={failed}
        retry={t('retry')}
        onRetry={() => {
          setFailed(null);
          setAttempt((n) => n + 1);
        }}
      />
    );
  }

  return (
    <CellsProvider value={cells}>
      <ListGrid<SnapshotRow>
        // A retry starts the grid over: it keeps `load` in a ref.
        key={`${orgId}:${attempt}`}
        name="vendor_snapshots"
        label={t('title')}
        columns={columns}
        load={load}
        search={t('search_placeholder')}
        empty={SnapshotsEmpty}
        unsortable={UNSORTABLE}
        defaultOrder={{ id: 'when', direction: 'desc' }}
        minWidth="56rem"
      >
        <TriggerBridge triggerRef={triggerRef} />
      </ListGrid>
    </CellsProvider>
  );
};

SnapshotsGrid.displayName = 'SnapshotsGrid';
