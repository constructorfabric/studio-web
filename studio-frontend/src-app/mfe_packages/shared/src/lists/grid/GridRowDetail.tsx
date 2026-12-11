/**
 * A row that opens in place: what a click on a row (or its Edit, its Browse)
 * shows opens in a full-width row right under it, inside the table, instead of
 * in a card under the whole list (Releases › History, Organization ›
 * Connections, walk 2026-12-03).
 *
 * The kit's DataGrid (ui-kit 0.4.10) has no detail row: a table body draws one
 * `row` component per record, and a plugin may only replace that component
 * (`registerComponent('row', …)`, as the row-click and tree plugins do). So
 * this plugin wraps whatever row the grid draws -- the kit's own, row-click's,
 * the tree's -- and draws the detail after it when its record is the open one.
 * The row it wraps is read from the grid's internal table service: the public
 * plugin context can register a row component but not read the one in place.
 * That read is the one reach past the kit's public surface (the
 * `data-grid-internal` symbol on `useDataGrid()`, #1148);
 * `GridRowDetail.test` renders the real DataGrid and fails when a ui-kit
 * upgrade moves the service. Until the kit grows a public detail row or row
 * read, a ui-kit bump must keep that test green.
 *
 * What the screen keeps: which row is open (`openId`) and what opens
 * (`render`). What this keeps: the row's `aria-expanded` and `aria-controls`,
 * focus into the detail when the user opened it from the table and back to
 * where it was when it closes, and Escape (in the detail or on its row)
 * asking `onClose`.
 */

import React, { memo, useEffect, useId, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react';
import { TableCell, TableRow, useDataGrid, type DataGridItem } from '@gears-frontx/ui-kit';
import styles from './ListGrid.module.css';

/** What a list opens under one of its rows. */
export interface GridRowDetailOptions<T extends DataGridItem> {
  /** The row open in place, by its id; `null` (or an id not shown) when none is. */
  openId: T['id'] | null;
  /** What opens under the row. */
  render: (row: T) => React.ReactNode;
  /** Escape in the detail, or on its row, asks to close it. The screen's own toggles open and close the rest. */
  onClose: () => void;
  /** The detail's spoken name, e.g. the row's name. */
  label?: (row: T) => string;
}

// The grid's records as its row components receive them; only `item` is read.
interface RowProps {
  record: { id: string | number; item: DataGridItem };
}

type RowComponent = React.ComponentType<RowProps>;

/** The row this plugin registers; `wrapped` holds the row it draws inside. */
type WrapperRow = React.FC<RowProps> & { wrapped?: React.RefObject<RowComponent | null> };

// The table service's two calls this plugin uses, off the grid's internal context.
interface InternalTable {
  useComponent: (name: 'row') => RowComponent;
  registerComponent: (name: 'row', component: React.ComponentType<RowProps>) => void;
}

const INTERNAL_KEY_DESCRIPTION = 'data-grid-internal';

/**
 * The grid's table service, or `null` when the kit no longer keeps it where 0.4.10 did (#1148). Exported for
 * `GridRowDetail.test` only.
 */
export function internalTable(grid: object): InternalTable | null {
  const key = Object.getOwnPropertySymbols(grid).find((s) => s.description === INTERNAL_KEY_DESCRIPTION);
  const internal = key ? (grid as Record<symbol, { table?: Partial<InternalTable> } | undefined>)[key] : undefined;
  const table = internal?.table;
  return table && typeof table.useComponent === 'function' && typeof table.registerComponent === 'function'
    ? (table as InternalTable)
    : null;
}

/** The screen's detail, handed from the plugin to the rows it wraps: rows draw in the table, not under the plugin. */
interface DetailStore {
  get: () => GridRowDetailOptions<DataGridItem> | null;
  set: (detail: GridRowDetailOptions<DataGridItem> | null) => void;
  subscribe: (listener: () => void) => () => void;
}

function detailStore(initial: GridRowDetailOptions<DataGridItem> | null): DetailStore {
  let detail = initial;
  const listeners = new Set<() => void>();
  return {
    get: () => detail,
    set: (next) => {
      if (next === detail) return;
      detail = next;
      listeners.forEach((listener) => listener());
    },
    subscribe: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

// The wrapped row, drawn again only when its record or the row component changes: an open or a close re-renders
// the wrappers, not every cell.
const BaseRow = memo(function BaseRow({ base: Base, record }: { base: RowComponent; record: RowProps['record'] }) {
  return <Base record={record} />;
});

/**
 * The plugin: put inside a `DataGrid`, after the plugins that draw rows.
 * `ListGrid` puts it there when given `detail`.
 */
export function GridRowDetail<T extends DataGridItem>({
  detail,
}: {
  detail: GridRowDetailOptions<T>;
}): React.ReactElement | null {
  const table = internalTable(useDataGrid());
  useEffect(() => {
    if (!table) console.error('[GridRowDetail] the DataGrid keeps no table service where ui-kit 0.4.10 did (#1148)');
  }, [table]);
  // The rows' ids are the records', whatever the list's own type: the wrapper reads the detail untyped.
  const untyped = detail as unknown as GridRowDetailOptions<DataGridItem>;
  return table ? <RowDetailPlugin table={table} detail={untyped} /> : null;
}

function RowDetailPlugin({
  table,
  detail,
}: {
  table: InternalTable;
  detail: GridRowDetailOptions<DataGridItem>;
}): null {
  const [store] = useState(() => detailStore(detail));
  useLayoutEffect(() => {
    store.set(detail);
  }, [store, detail]);
  // Unmounted, the wrapper may stay in place: it then opens nothing.
  useEffect(() => () => store.set(null), [store]);
  // The row the grid would draw without this plugin, kept for the wrapper to draw.
  const base = useRef<RowComponent | null>(null);
  const [Wrapper] = useState(() => {
    const DetailRowOf: WrapperRow = ({ record }) => <DetailRow record={record} base={base.current} store={store} />;
    DetailRowOf.displayName = 'GridRowDetailRow';
    DetailRowOf.wrapped = base;
    return DetailRowOf;
  });
  const current = table.useComponent('row');
  // Wrap the row in place, and again whenever a plugin mounted later puts its own row there. The wrapper draws
  // only once registered, so the row it wraps is known by then. A wrapper left by an earlier mount of this plugin
  // is unwrapped, so a detail never draws twice.
  useEffect(() => {
    if (current === Wrapper) return;
    base.current = (current as Partial<WrapperRow>).wrapped?.current ?? current;
    table.registerComponent('row', Wrapper);
  }, [current, Wrapper, table]);
  return null;
}

function DetailRow({
  record,
  base,
  store,
}: RowProps & { base: RowComponent | null; store: DetailStore }): React.ReactElement | null {
  const detail = useSyncExternalStore(store.subscribe, store.get, store.get);
  if (!base) return null;
  const open = !!detail && detail.openId !== null && String(detail.openId) === String(record.item.id);
  return (
    <>
      <BaseRow base={base} record={record} />
      {open && detail && <OpenDetail item={record.item} detail={detail} />}
    </>
  );
}

/** The focused element of the document or shadow root `node` lives in. */
function activeIn(node: Node): Element | null {
  const root = node.getRootNode() as Document | ShadowRoot;
  return root.activeElement ?? null;
}

function OpenDetail({ item, detail }: { item: DataGridItem; detail: GridRowDetailOptions<DataGridItem> }) {
  const id = useId();
  const tr = useRef<HTMLTableRowElement>(null);
  const region = useRef<HTMLDivElement>(null);
  const [span, setSpan] = useState(1);
  // The latest close, for the listeners set up once.
  const close = useRef(detail.onClose);
  useLayoutEffect(() => {
    close.current = detail.onClose;
  });

  useLayoutEffect(() => {
    const own = tr.current;
    const row = own?.previousElementSibling as HTMLTableRowElement | null;
    if (!own || !row) return;
    // Every column the row draws, the kit's extra ones (select, actions) with them.
    setSpan(Math.max(1, [...row.cells].reduce((sum, cell) => sum + (cell.colSpan || 1), 0)));
    row.setAttribute('aria-expanded', 'true');
    row.setAttribute('aria-controls', id);
    const onRowKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && !e.defaultPrevented) {
        e.preventDefault();
        close.current();
      }
    };
    row.addEventListener('keydown', onRowKey);

    // Opened from the table (a click on the row or one of its buttons): focus moves in, unless a field in the
    // detail took it already (`autoFocus`). Opened by the screen on its own (the newest build, a link), it stays
    // where it is.
    const shown = region.current;
    const opener = activeIn(own);
    const fromTable = !!opener && !own.contains(opener) && !!own.closest('table')?.contains(opener);
    if (fromTable) shown?.focus();
    return () => {
      row.removeEventListener('keydown', onRowKey);
      row.setAttribute('aria-expanded', 'false');
      row.removeAttribute('aria-controls');
      // Closed with focus inside (or lost with the detail's nodes): back to where it came from, else the row's own
      // toggle, else the row when it takes focus.
      const now = activeIn(row);
      const lost = !now || now === row.ownerDocument.body || (shown?.contains(now) ?? false);
      if (!lost) return;
      const toggle = row.querySelector<HTMLElement>('[aria-expanded]');
      const back = [fromTable ? opener : null, toggle, row].find(
        (el): el is HTMLElement => el instanceof HTMLElement && el.isConnected && el.tabIndex >= 0
      );
      back?.focus();
    };
  }, [id]);

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === 'Escape' && !e.defaultPrevented) {
      e.preventDefault();
      e.stopPropagation();
      close.current();
    }
  };

  return (
    <TableRow ref={tr} className={styles.detailRow} data-grid-row-detail={item.id}>
      <TableCell colSpan={span} className={styles.detailCell}>
        <div
          ref={region}
          id={id}
          role="region"
          aria-label={detail.label?.(item)}
          tabIndex={-1}
          className={styles.detail}
          onKeyDown={onKeyDown}
        >
          {detail.render(item)}
        </div>
      </TableCell>
    </TableRow>
  );
}
