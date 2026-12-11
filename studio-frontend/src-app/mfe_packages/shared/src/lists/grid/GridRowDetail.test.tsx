import React, { useState } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { DataGridRowActionsPlugin, DataGridRowClickPlugin, useDataGrid, type DataGridTableColumn } from '@gears-frontx/ui-kit';
import { internalTable } from './GridRowDetail';
import { GridEmpty } from './GridStates';
import { ListGrid } from './ListGrid';
import { useLocalGridLoad } from './localGridLoad';
import { stubResizeObserver } from '@frontx-test-utils/stubResizeObserver';

// The kit's DataGrid measures its table.
stubResizeObserver();

interface Row {
  id: string;
  name: string;
}

const ROWS: Row[] = [
  { id: '1', name: 'Alpha' },
  { id: '2', name: 'Beta' },
];

const COLUMNS: DataGridTableColumn<Row>[] = [
  { id: 'name', label: 'Name' },
  { id: 'id', label: 'Id' },
];

const Empty: React.FC = () => <GridEmpty title="Nothing yet" noMatches="Nothing matched" />;

const Actions: React.FC<{ item: Row }> = ({ item }) => <button type="button">Edit {item.name}</button>;

/** A list whose row click toggles its detail, as Releases › History does. */
const List: React.FC<{ actions?: boolean }> = ({ actions }) => {
  const { load, reloadBridge } = useLocalGridLoad(ROWS, {});
  const [open, setOpen] = useState<string | null>(null);
  return (
    <ListGrid<Row>
      name="detail_list"
      columns={COLUMNS}
      load={load}
      empty={Empty}
      detail={{
        openId: open,
        render: (row) => (
          <>
            <p>Details of {row.name}</p>
            <button type="button">Inside</button>
          </>
        ),
        onClose: () => setOpen(null),
        label: (row) => `${row.name} details`,
      }}
    >
      <DataGridRowClickPlugin<Row> click={(row) => setOpen((was) => (was === row.id ? null : row.id))} />
      {actions && <DataGridRowActionsPlugin<Row> component={Actions} />}
      {reloadBridge}
    </ListGrid>
  );
};

/** The `<tr>` a cell's text sits in. */
const rowOf = (text: string) => screen.getByText(text).closest('tr') as HTMLTableRowElement;

afterEach(cleanup);

/** What a failure here means: the one reach past the kit's public surface broke. */
const KIT_MOVED =
  "ui-kit's DataGrid no longer keeps its table service under the `data-grid-internal` symbol, " +
  'where GridRowDetail reads it: every list that opens a row in place lost its detail. See #1148.';

describe('GridRowDetail against the real ui-kit DataGrid (#1148)', () => {
  it('finds the grid\'s internal table service and draws the detail row through it', async () => {
    const report = vi.fn<(table: ReturnType<typeof internalTable>) => void>();
    // A plugin like any other, inside the kit's own DataGrid (ListGrid draws it; nothing here is mocked).
    const Probe: React.FC = () => {
      report(internalTable(useDataGrid()));
      return null;
    };
    const ProbedList: React.FC = () => {
      const { load, reloadBridge } = useLocalGridLoad(ROWS, {});
      return (
        <ListGrid<Row>
          name="probed_list"
          columns={COLUMNS}
          load={load}
          empty={Empty}
          detail={{ openId: '1', render: (row) => <p>Details of {row.name}</p>, onClose: () => undefined }}
        >
          <Probe />
          {reloadBridge}
        </ListGrid>
      );
    };
    render(<ProbedList />);
    await screen.findByText('Alpha');

    expect(report, 'the probe never ran inside the DataGrid').toHaveBeenCalled();
    expect(report.mock.lastCall?.[0], KIT_MOVED).not.toBeNull();
    await waitFor(() => expect(document.querySelector('[data-grid-row-detail="1"]'), KIT_MOVED).not.toBeNull());
  });
});

describe('GridRowDetail', () => {
  it('opens a full-width row right under the clicked one, and closes it on a second click', async () => {
    render(<List />);
    await screen.findByText('Alpha');
    const alpha = rowOf('Alpha');
    fireEvent.click(alpha);
    const region = await screen.findByRole('region', { name: 'Alpha details' });
    const detail = region.closest('tr') as HTMLTableRowElement;
    expect(detail.getAttribute('data-grid-row-detail')).toBe('1');
    // Inside the table, straight after its row, one cell across every column.
    expect(alpha.nextElementSibling).toBe(detail);
    expect(detail.cells).toHaveLength(1);
    expect(detail.cells[0].colSpan).toBe(alpha.cells.length);
    expect(alpha.getAttribute('aria-expanded')).toBe('true');
    expect(alpha.getAttribute('aria-controls')).toBe(region.id);

    fireEvent.click(alpha);
    await waitFor(() => expect(screen.queryByRole('region')).toBeNull());
    expect(alpha.getAttribute('aria-expanded')).toBe('false');
    expect(alpha.hasAttribute('aria-controls')).toBe(false);
  });

  it('moves the detail to another row when that one is clicked', async () => {
    render(<List />);
    await screen.findByText('Alpha');
    fireEvent.click(rowOf('Alpha'));
    await screen.findByText('Details of Alpha');
    fireEvent.click(rowOf('Beta'));
    await screen.findByText('Details of Beta');
    expect(screen.queryByText('Details of Alpha')).toBeNull();
    expect(rowOf('Beta').nextElementSibling?.getAttribute('data-grid-row-detail')).toBe('2');
    expect(rowOf('Alpha').getAttribute('aria-expanded')).toBe('false');
  });

  it('takes focus in when opened from the table and gives it back on Escape', async () => {
    render(<List />);
    await screen.findByText('Alpha');
    const alpha = rowOf('Alpha');
    alpha.focus();
    fireEvent.click(alpha);
    const region = await screen.findByRole('region', { name: 'Alpha details' });
    await waitFor(() => expect(document.activeElement).toBe(region));

    fireEvent.keyDown(screen.getByRole('button', { name: 'Inside' }), { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('region')).toBeNull());
    expect(document.activeElement).toBe(alpha);
  });

  it('leaves focus alone when the screen opens a row by itself', async () => {
    const Opened: React.FC = () => {
      const { load } = useLocalGridLoad(ROWS, {});
      return (
        <ListGrid<Row>
          name="opened_list"
          columns={COLUMNS}
          load={load}
          empty={Empty}
          detail={{ openId: '2', render: (row) => <p>Details of {row.name}</p>, onClose: () => undefined }}
        />
      );
    };
    render(<Opened />);
    await screen.findByText('Details of Beta');
    expect(document.activeElement).toBe(document.body);
  });

  it("keeps a field in the detail on the screen's state as it is typed", async () => {
    const Typed: React.FC = () => {
      const { load } = useLocalGridLoad(ROWS, {});
      const [value, setValue] = useState('');
      return (
        <>
          <ListGrid<Row>
            name="typed_list"
            columns={COLUMNS}
            load={load}
            empty={Empty}
            detail={{
              openId: '1',
              render: () => <input aria-label="Value" value={value} onChange={(e) => setValue(e.target.value)} />,
              onClose: () => undefined,
            }}
          />
          <output>{value}</output>
        </>
      );
    };
    render(<Typed />);
    const field = (await screen.findByLabelText('Value')) as HTMLInputElement;
    fireEvent.change(field, { target: { value: 'ab' } });
    fireEvent.change(field, { target: { value: 'abc' } });
    expect(field.value).toBe('abc');
    expect(screen.getByText('abc').tagName).toBe('OUTPUT');
  });

  it('closes on Escape on its row', async () => {
    render(<List />);
    await screen.findByText('Alpha');
    fireEvent.click(rowOf('Alpha'));
    await screen.findByRole('region');
    fireEvent.keyDown(rowOf('Alpha'), { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('region')).toBeNull());
  });

  it("spans the kit's extra columns too", async () => {
    render(<List actions />);
    await screen.findByText('Alpha');
    const alpha = rowOf('Alpha');
    fireEvent.click(alpha);
    const detail = (await screen.findByRole('region')).closest('tr') as HTMLTableRowElement;
    expect(alpha.cells.length).toBeGreaterThan(COLUMNS.length);
    expect(detail.cells[0].colSpan).toBe(alpha.cells.length);
  });
});
