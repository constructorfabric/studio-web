/**
 * The Vendor snapshots list on the portal's grid (#1135): what a row is, what
 * the search matches, how a column sorts, and how a page is read. The server
 * pages newest first (`?offset=&limit=`) and neither searches nor sorts, so a
 * plain page is the server's page; a search or another order reads every
 * snapshot (pages of the most the server answers) and applies it here.
 */

import type { DataGridLoadContext, DataGridLoadResult } from '@gears-frontx/ui-kit';
import { pageOfRows, searchQuery, shownRows } from '@constructor-studio/mfe-shared/grid';
import type { VendorSnapshot, VendorSnapshotList } from '../api/types';
import { isSettled, newestFirst } from './snapshots';

/** A snapshot as a grid row: the run is its identity. */
export type SnapshotRow = VendorSnapshot & { id: string };

export const toRow = (s: VendorSnapshot): SnapshotRow => ({ ...s, id: s.run_id });

/** The most snapshots one read answers (`limit` is 1..=200 on the server). */
export const SERVER_PAGE_MAX = 200;
/** How many snapshots a search or a sort reads at most. */
export const READ_ALL_CAP = 2000;

/** The texts the search box matches. */
export function snapshotSearchTexts(row: SnapshotRow): string[] {
  return [
    `${row.source_repository}@${row.git_ref}`,
    row.target_repository,
    row.company ?? '',
    row.label,
    row.branch ?? '',
    row.commit ?? '',
    row.status,
  ];
}

const text = (a: string, b: string) => a.localeCompare(b, undefined, { sensitivity: 'base', numeric: true });

/** Per column id: ascending. Commit is not sorted. */
export const SNAPSHOT_COMPARE: Readonly<Record<string, (a: SnapshotRow, b: SnapshotRow) => number>> = {
  when: (a, b) => (a.created_at < b.created_at ? -1 : a.created_at > b.created_at ? 1 : 0),
  source: (a, b) => text(`${a.source_repository}@${a.git_ref}`, `${b.source_repository}@${b.git_ref}`),
  target: (a, b) => text(`${a.company ?? ''}/${a.target_repository}`, `${b.company ?? ''}/${b.target_repository}`),
  by: (a, b) => text(a.requested_by, b.requested_by),
  status: (a, b) => text(a.status, b.status),
};

export const UNSORTABLE = ['commit'];

/** Whether the grid asks for nothing the server does not do itself: no search, newest first. */
export function serverCanAnswer(context: DataGridLoadContext): boolean {
  if (searchQuery(context.filters).trim()) return false;
  const order = context.order?.[0];
  return !order || (order.column === 'when' && order.direction === 'desc');
}

/** Reads `limit` snapshots from `offset`, newest first. */
export type ReadSnapshots = (offset: number, limit: number) => Promise<VendorSnapshotList | null | undefined>;

/** Every snapshot, a server page at a time, up to READ_ALL_CAP. */
export async function readAll(read: ReadSnapshots, signal?: AbortSignal): Promise<VendorSnapshot[]> {
  const all: VendorSnapshot[] = [];
  for (let offset = 0; offset < READ_ALL_CAP; offset += SERVER_PAGE_MAX) {
    const list = await read(offset, SERVER_PAGE_MAX);
    signal?.throwIfAborted();
    const items = list?.items ?? [];
    all.push(...items);
    const total = list?.total ?? all.length;
    if (items.length < SERVER_PAGE_MAX || all.length >= total) break;
  }
  return all;
}

/** One page of the list as the grid asks for it. */
export async function loadSnapshots(
  context: DataGridLoadContext,
  read: ReadSnapshots
): Promise<DataGridLoadResult<SnapshotRow>> {
  const { page, limit } = context.pagination ?? { page: 1, limit: 25 };
  if (serverCanAnswer(context)) {
    const list = await read((page - 1) * limit, limit);
    context.signal?.throwIfAborted();
    const items = list?.items ?? [];
    return { results: newestFirst(items).map(toRow), total: list?.total ?? items.length };
  }
  const rows = (await readAll(read, context.signal)).map(toRow);
  const shown = shownRows(rows, context, { search: snapshotSearchTexts, compare: SNAPSHOT_COMPARE });
  return pageOfRows(shown, context);
}

/** Whether any row on screen is still being published: the list is read again until none is. */
export const anyRunning = (rows: readonly VendorSnapshot[]) => rows.some((s) => !isSettled(s.status));
