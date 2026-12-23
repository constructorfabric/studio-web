import React from 'react';
import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { DataGridTableColumn } from '@gears-frontx/ui-kit';
import en from './i18n/en.json';
import ru from './i18n/ru.json';
import { sourceRow } from '../model/sourceRows.fixture';
import {
  CLONE_ACTIONS,
  CLONE_CAUSES,
  type FactRow,
  type SourceRow,
  type SourcesTableRow,
} from '../model/sourceRows';
import type { SourceRowActions } from '../hooks/useSourceRowActions';
import { screenText, type ScreenText, type SourceFactColumn } from '@constructor-studio/mfe-shared';

/** Each cell of the Sources table (#688). */

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  useFormatters: () => ({
    formatRelative: (value: string | number) => `rel ${new Date(value).toISOString()}`,
  }),
}));

vi.mock('../shared/dayTime', () => ({
  useDayTime: () => (value: string) => `day ${new Date(value).toISOString()}`,
}));

vi.mock('../shared/daysAgo', () => ({
  useDaysAgo: () => (back: number) => `${back} back`,
}));

/** A dictionary's words as `ScreenText`: `{name}` filled from the params, a missing key as itself. */
const { textOf } = vi.hoisted(() => ({
  textOf:
    (make: typeof screenText) =>
    (dictionary: Record<string, string>, language = 'en'): ScreenText =>
      make(
        (key, params) =>
          (dictionary[key] ?? key).replace(/\{(\w+)\}/g, (match, name: string) =>
            params?.[name] !== undefined ? String(params[name]) : match
          ),
        language
      ),
}));

vi.mock('../../i18n', async () => {
  const { screenText: make } = await import('@constructor-studio/mfe-shared');
  return {
    useSourcesText: () => textOf(make)(en),
  };
});
// The sync engine's reasons are its own dictionary's (mfe-shared), not the frame's.
vi.mock('@constructor-studio/project-git-shared/artifacts/sync', async (importOriginal) => {
  const { screenText: make } = await import('@constructor-studio/mfe-shared');
  const said = { artifacts_reason_task_lost: 'the gear stopped answering for this task' };
  return {
    ...(await importOriginal<typeof import('@constructor-studio/project-git-shared/artifacts/sync')>()),
    useSyncText: () => textOf(make)(said),
  };
});

import { sourceColumns } from './sourceColumns';
import { stubResizeObserver } from '@constructor-studio/shell-sdk/testing';

const dictionaryText = textOf(screenText);

const PROVIDERS: Record<string, string> = { github: 'GitHub', gitlab: 'GitLab' };

const actions: SourceRowActions = {
  connectionsRead: true,
  providerName: (provider) => PROVIDERS[provider] ?? provider,
  syncNow: vi.fn(),
  cancelSync: vi.fn(),
  changeShareMode: vi.fn(),
  shareSaves: {},
  changeBranch: vi.fn(async () => undefined),
  detach: vi.fn(),
  detaching: new Set<string>(),
  openSyncRun: vi.fn(),
};

const WEEK = { open: 2, merged: 1, commits: 5, days: [0, 0, 1, 0, 0, 1, 0] };

function columns(windowDays: number | null = 7, container?: HTMLElement) {
  return sourceColumns({ t: dictionaryText(en), windowDays, actions, scale: 3, container });
}

const column = (id: string, windowDays?: number | null, container?: HTMLElement) =>
  columns(windowDays, container).find((entry) => entry.id === id) as DataGridTableColumn<SourceRow>;

function cell(id: string, row: SourceRow, container?: HTMLElement) {
  const { render: draw } = column(id, 7, container);
  return render(<>{typeof draw === 'function' ? draw(row) : draw}</>);
}

beforeEach(() => {
  stubResizeObserver();
});

afterEach(() => {
  cleanup();
});

describe('the headers', () => {
  it('name the eight columns, in order, with the activity window', () => {
    expect(columns().map((entry) => [entry.id, entry.label])).toEqual([
      ['source', 'Source'],
      ['role', 'Role'],
      ['share', 'Changes'],
      ['pull_requests', 'Pull requests · 7 days'],
      ['commits', 'Commits · 7 days'],
      ['last_sync', 'Last sync'],
      ['clone', 'Working copy'],
      ['actions', 'Actions'],
    ]);
  });

  // The kit's header (0.4.3): 10px uppercase monospace (0.6em a character), 1rem padding each side,
  // and 4px to spare so rounding does not cut the last letter.
  it.each([
    ['en', en],
    ['ru', ru],
  ] as const)('fit their fixed widths in %s', (language, words) => {
    const fixed = sourceColumns({ t: dictionaryText(words, language), windowDays: 7, actions, scale: 3 })
      .filter((entry) => entry.id !== 'actions' && String(entry.width).endsWith('rem'))
      .map((entry) => [entry.label, (String(entry.label).length * 6 + 32 + 4) / 16 <= parseFloat(String(entry.width))]);
    expect(fixed.filter(([, fits]) => !fits)).toEqual([]);
  });

  it('leave the window out when the activity was not read', () => {
    expect(column('pull_requests', null).label).toBe('Pull requests');
    expect(column('commits', null).label).toBe('Commits');
  });

  it('hide the Actions header from the eye, not from a screen reader', () => {
    const Header = column('actions').headerComponent as React.ComponentType<{
      column: DataGridTableColumn<SourceRow>;
    }>;
    render(<Header column={column('actions')} />);

    expect(screen.getByText('Actions').className).toMatch(/visuallyHidden/);
  });
});

describe('the Source cell', () => {
  it("shows the provider, the name, and the path with the config's branch", () => {
    const { container } = cell('source', sourceRow());

    expect(screen.getByRole('img', { name: 'GitHub' }).getAttribute('title')).toBe('GitHub');
    expect(screen.getByText('api')).toBeTruthy();
    expect(container.querySelector('[title="acme/api · main"]')?.textContent).toBe('acme/api · main');
    expect(container.querySelector('.lucide-github')).not.toBeNull();
  });

  it('gives the name and the path in full as their titles, for when they are cut', () => {
    const { container } = cell(
      'source',
      sourceRow({ fullPath: 'acme/a-long-repository-name', name: 'a-long-repository-name' })
    );

    expect(screen.getByText('a-long-repository-name').getAttribute('title')).toBe('a-long-repository-name');
    expect(container.querySelector('[title="acme/a-long-repository-name · main"]')?.textContent).toBe(
      'acme/a-long-repository-name · main'
    );
  });

  it('shows the path alone without a branch', () => {
    cell('source', sourceRow({ branch: null }));

    expect(screen.getByText('acme/api')).toBeTruthy();
    expect(screen.getAllByRole('link')).toHaveLength(1);
  });

  it('links the path to the repository and the branch to its page, each in a new tab', () => {
    cell('source', sourceRow());

    const repository = screen.getByRole('link', { name: 'Open acme/api in GitHub' });
    expect(repository.getAttribute('href')).toBe('https://github.com/acme/api');
    expect(repository.getAttribute('target')).toBe('_blank');
    expect(repository.getAttribute('rel')).toBe('noopener noreferrer');
    expect(repository.textContent).toBe('acme/api');
    const branch = screen.getByRole('link', { name: 'Open branch main of acme/api in GitHub' });
    expect(branch.getAttribute('href')).toBe('https://github.com/acme/api/tree/main');
    expect(branch.getAttribute('target')).toBe('_blank');
    expect(branch.getAttribute('rel')).toBe('noopener noreferrer');
  });

  it("opens a self-hosted GitLab repository and its branch from its connection's API base", () => {
    cell(
      'source',
      sourceRow({
        provider: 'gitlab',
        name: 'platform-api',
        fullPath: 'acme/platform/api',
        cloneUrl: 'git@gitlab.example.com:acme/platform/api.git',
        baseUrl: 'https://gitlab.example.com/api/v4',
      })
    );

    expect(
      screen.getByRole('link', { name: 'Open acme/platform/api in GitLab' }).getAttribute('href')
    ).toBe('https://gitlab.example.com/acme/platform/api');
    expect(
      screen
        .getByRole('link', { name: 'Open branch main of acme/platform/api in GitLab' })
        .getAttribute('href')
    ).toBe('https://gitlab.example.com/acme/platform/api/-/tree/main');
  });

  it('keeps a click on a link from reaching the row', () => {
    const onRow = vi.fn();
    const { render: draw } = column('source');
    render(<div onClick={onRow}>{typeof draw === 'function' ? draw(sourceRow()) : draw}</div>);

    fireEvent.click(screen.getByRole('link', { name: 'Open acme/api in GitHub' }));
    fireEvent.click(screen.getByRole('link', { name: 'Open branch main of acme/api in GitHub' }));

    expect(onRow).not.toHaveBeenCalled();
  });

  it('shows the path as text when nothing says where the repository lives', () => {
    cell('source', sourceRow({ cloneUrl: 'git@github.com:acme/api.git' }));

    expect(screen.queryByRole('link')).toBeNull();
    expect(screen.getByText('acme/api · main')).toBeTruthy();
  });

  it('draws a provider it has no mark for as a cloud, and no provider without a name', () => {
    const unknown = cell('source', sourceRow({ provider: 'azure' }));
    expect(screen.getByRole('img', { name: 'azure' })).toBeTruthy();
    expect(unknown.container.querySelector('.lucide-cloud')).not.toBeNull();
    cleanup();

    const none = cell('source', sourceRow({ provider: null }));
    expect(screen.queryByRole('img')).toBeNull();
    expect(none.container.querySelector('.lucide-cloud')).not.toBeNull();
  });
});

describe('the Role cell', () => {
  it('says what the source is: its provider', () => {
    const { container } = cell('role', sourceRow());

    expect(container.textContent).toBe('GitHub');
    expect(container.querySelector('[aria-hidden="true"]')).not.toBeNull();
  });

  it('is a dash when the provider is not known', () => {
    const { container } = cell('role', sourceRow({ provider: null }));

    expect(container.textContent).toBe('—');
  });
});

describe('the Changes cell', () => {
  const shareCell = (row: SourceRow, saves: Record<string, { mode: 'branch' | 'pull_request'; failed: boolean }> = {}) => {
    const entry = sourceColumns({ t: dictionaryText(en), windowDays: 7, actions: { ...actions, shareSaves: saves }, scale: 3 }).find(
      (c) => c.id === 'share'
    ) as DataGridTableColumn<SourceRow>;
    return render(<>{typeof entry.render === 'function' ? entry.render(row) : null}</>);
  };

  it("shows the source's share mode and writes a change", () => {
    const row = sourceRow();
    shareCell(row);
    const select = screen.getByRole('combobox', { name: 'How changes to api are shared' }) as HTMLSelectElement;
    expect(select.value).toBe('branch');
    fireEvent.change(select, { target: { value: 'pull_request' } });
    expect(actions.changeShareMode).toHaveBeenCalledWith(row, 'pull_request');
  });

  it('offers a pull request only on GitHub, keeping one already chosen', () => {
    shareCell(sourceRow({ provider: 'gitlab' }));
    const option = screen.getByRole('option', { name: 'Through a pull request (GitHub only)' }) as HTMLOptionElement;
    expect(option.disabled).toBe(true);
    cleanup();

    shareCell(sourceRow({ provider: 'gitlab', shareMode: 'pull_request' }));
    expect((screen.getByRole('option', { name: 'Through a pull request (GitHub only)' }) as HTMLOptionElement).disabled).toBe(
      false
    );
  });

  it('shows the mode being saved, disabled, and says when it was not saved', () => {
    const row = sourceRow();
    shareCell(row, { [row.id]: { mode: 'pull_request', failed: false } });
    const select = screen.getByRole('combobox') as HTMLSelectElement;
    expect(select.value).toBe('pull_request');
    expect(select.disabled).toBe(true);
    expect(screen.getByText('Saving…')).toBeTruthy();
    cleanup();

    shareCell(row, { [row.id]: { mode: 'pull_request', failed: true } });
    expect((screen.getByRole('combobox') as HTMLSelectElement).disabled).toBe(false);
    expect(screen.getByRole('status').textContent).toBe('Not saved');
  });

  it("is a dash on another kit's row", () => {
    const entry = columns().find((c) => c.id === 'share') as DataGridTableColumn<SourcesTableRow>;
    const { container } = render(<>{typeof entry.render === 'function' ? entry.render(factRow()) : null}</>);
    expect(container.textContent).toBe('—');
  });
});

/** Another kit's row: the files uploaded to the project. */
function factRow(overrides: Partial<FactRow['row']> = {}, columnId = 'specs'): FactRow {
  return {
    kind: 'fact',
    id: `${columnId}:uploads`,
    columnId,
    row: {
      id: 'uploads',
      name: 'Uploaded files',
      note: 'Files added to this project',
      lastAt: '2026-10-22T09:00:00Z',
      fact: { text: '3 specs', value: 3 },
      ...overrides,
    },
  };
}

/** Another kit's column: what it knows of each source, by full path. */
function specsColumn(overrides: Partial<SourceFactColumn> = {}): SourceFactColumn {
  return {
    id: 'specs',
    label: 'Specs',
    cells: {
      'acme/api': { text: '12 specs', detail: '40 doc files', value: 12 },
      'acme/empty': { text: '0 specs', value: 0 },
    },
    open: { label: 'Open specs from this source', source: vi.fn() },
    ...overrides,
  };
}

function factColumns(facts: readonly SourceFactColumn[]) {
  return sourceColumns({ t: dictionaryText(en), windowDays: 7, actions, scale: 3, facts });
}

function factCell(facts: readonly SourceFactColumn[], id: string, row: SourcesTableRow) {
  const entry = factColumns(facts).find((c) => c.id === id) as DataGridTableColumn<SourcesTableRow>;
  return render(<>{typeof entry.render === 'function' ? entry.render(row) : null}</>);
}

describe("another kit's columns", () => {
  it('come after Changes, in the order given, each under its own label and width', () => {
    const tests: SourceFactColumn = { id: 'tests', label: 'Tests', width: '9rem', cells: {} };
    const entries = factColumns([specsColumn(), tests]);
    expect(entries.map((entry) => entry.id).slice(2, 6)).toEqual(['share', 'fact:specs', 'fact:tests', 'pull_requests']);
    expect(entries.find((entry) => entry.id === 'fact:specs')).toMatchObject({ label: 'Specs', width: '12rem' });
    expect(entries.find((entry) => entry.id === 'fact:tests')).toMatchObject({ label: 'Tests', width: '9rem' });
  });

  it("show what the kit knows of the row's repository, by its full path, with the detail after", () => {
    const column = specsColumn();
    const { container } = factCell([column], 'fact:specs', sourceRow());
    expect(container.textContent).toBe('12 specs · 40 doc files');
    const link = screen.getByRole('button', { name: '12 specs' });
    expect(link.getAttribute('title')).toBe('Open specs from this source');
    fireEvent.click(link);
    expect(column.open?.source).toHaveBeenCalledWith('acme/api');
  });

  it('read a zero plainly, with nothing to open', () => {
    const { container } = factCell([specsColumn()], 'fact:specs', sourceRow({ fullPath: 'acme/empty' }));
    expect(container.textContent).toBe('0 specs');
    expect(screen.queryByRole('button')).toBeNull();
  });

  it('read a count plainly where the kit opens nothing, as with its tab off', () => {
    const { container } = factCell([specsColumn({ open: undefined })], 'fact:specs', sourceRow());
    expect(container.textContent).toBe('12 specs · 40 doc files');
    expect(screen.queryByRole('button')).toBeNull();
  });

  it('are a dash where the kit knows nothing of the repository', () => {
    const { container } = factCell([specsColumn()], 'fact:specs', sourceRow({ fullPath: 'acme/unknown' }));
    expect(container.textContent).toBe('—');
    expect(screen.queryByRole('button')).toBeNull();
  });
});

describe("another kit's row", () => {
  it('shows its name and what it is where a source shows its repository', () => {
    const { container } = factCell([specsColumn()], 'source', factRow());
    expect(screen.getByText('Uploaded files').getAttribute('title')).toBe('Uploaded files');
    expect(screen.getByText('Files added to this project')).toBeTruthy();
    expect(container.querySelector('.lucide-upload')).not.toBeNull();
    expect(screen.queryByRole('link')).toBeNull();
  });

  it("shows its own fact in its column, opened as the row says, and a dash in another kit's", () => {
    const run = vi.fn();
    const tests: SourceFactColumn = { id: 'tests', label: 'Tests', cells: {} };
    const row = factRow({ open: { label: 'Open uploaded files', run } });
    factCell([specsColumn(), tests], 'fact:specs', row);
    const link = screen.getByRole('button', { name: '3 specs' });
    expect(link.getAttribute('title')).toBe('Open uploaded files');
    fireEvent.click(link);
    expect(run).toHaveBeenCalledTimes(1);
    cleanup();

    expect(factCell([specsColumn(), tests], 'fact:tests', row).container.textContent).toBe('—');
  });

  it('reads its fact plainly where it opens nothing', () => {
    expect(factCell([specsColumn()], 'fact:specs', factRow()).container.textContent).toBe('3 specs');
    expect(screen.queryByRole('button')).toBeNull();
  });

  it('is a dash where only a repository has something to say, and reads Not applicable for pull requests', () => {
    for (const id of ['role', 'share', 'commits', 'clone']) {
      expect(factCell([], id, factRow()).container.textContent).toBe('—');
      cleanup();
    }
    expect(factCell([], 'pull_requests', factRow()).container.textContent).toBe(en.not_applicable);
  });

  it('says when it last changed under Last sync, and a dash when it never did', () => {
    expect(factCell([], 'last_sync', factRow()).container.textContent).toBe('day 2026-10-22T09:00:00.000Z');
    cleanup();
    expect(factCell([], 'last_sync', factRow({ lastAt: null })).container.textContent).toBe('—');
  });
});

/** The week's chart once its lazy chunk has arrived. */
async function loadedChart(container: HTMLElement): Promise<HTMLElement> {
  // The first test to ask transforms Recharts: well over waitFor's default second.
  await waitFor(() => expect(container.querySelector('.recharts-wrapper')).not.toBeNull(), { timeout: 10_000 });
  return container.querySelector('.recharts-wrapper') as HTMLElement;
}

describe('the Pull requests cell', () => {
  it('keeps the chart box and its name while the chart loads', async () => {
    const { container } = cell('pull_requests', sourceRow({ activity: WEEK }));
    const name = 'Pull requests per day, oldest first: 0, 0, 1, 0, 0, 1, 0';

    expect(container.querySelector('[data-sparkline-pending]')).not.toBeNull();
    expect(screen.getByRole('img', { name })).toBeTruthy();
    await waitFor(() => expect(container.querySelector('[data-sparkline-pending]')).toBeNull(), { timeout: 10_000 });
    expect(container.querySelector('[data-chart]')).not.toBeNull();
    expect(screen.getByRole('img', { name })).toBeTruthy();
  });

  it('shows the open and merged counts beside the week', () => {
    cell('pull_requests', sourceRow({ activity: WEEK }));

    expect(screen.getByText('2 open')).toBeTruthy();
    expect(screen.getByText('1 merged')).toBeTruthy();
    expect(
      screen.getByRole('img', { name: 'Pull requests per day, oldest first: 0, 0, 1, 0, 0, 1, 0' })
    ).toBeTruthy();
  });

  it('names each bar by how many days back it is', async () => {
    const measure = HTMLElement.prototype.getBoundingClientRect;
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement
    ) {
      if (!this.classList.contains('recharts-responsive-container')) return measure.call(this);
      return { x: 0, y: 0, top: 0, left: 0, width: 96, height: 24, right: 96, bottom: 24 } as DOMRect;
    });
    const { container } = cell('pull_requests', sourceRow({ activity: WEEK }));
    const chart = await loadedChart(container);

    // Seven bars across 96px: the fourth from the end is three days back.
    fireEvent.mouseMove(chart, { clientX: 48, clientY: 12 });
    await waitFor(() => expect(screen.getByText('3 back')).toBeTruthy());
    fireEvent.mouseMove(chart, { clientX: 94, clientY: 12 });
    await waitFor(() => expect(screen.getByText('0 back')).toBeTruthy());
  });

  it("opens the week's tooltip in the table's container", async () => {
    const root = document.body.appendChild(document.createElement('div'));
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue({
      x: 0, y: 0, top: 0, left: 0, width: 96, height: 24, right: 96, bottom: 24,
    } as DOMRect);
    const { container } = cell('pull_requests', sourceRow({ activity: WEEK }), root);
    const chart = await loadedChart(container);

    fireEvent.pointerEnter(container.querySelector('[data-chart]') as HTMLElement);
    fireEvent.mouseMove(chart, {
      clientX: 94,
      clientY: 12,
    });
    await waitFor(() => expect(within(root).getByText('0 back')).toBeTruthy());
    root.remove();
  });

  it('says the activity is unavailable when it was not read', () => {
    cell('pull_requests', sourceRow({ activity: null }));

    expect(screen.getByText('Pull request activity unavailable')).toBeTruthy();
    expect(screen.queryByRole('img')).toBeNull();
  });
});

describe('the Commits cell', () => {
  it('shows the count, or a dash when it is missing', () => {
    cell('commits', sourceRow({ activity: WEEK }));
    expect(screen.getByText('5')).toBeTruthy();
    cleanup();

    cell('commits', sourceRow({ activity: null }));
    expect(screen.getByText('—')).toBeTruthy();
  });
});

describe('the Last sync cell', () => {
  const lines = (row: SourceRow) =>
    [...cell('last_sync', row).container.querySelectorAll('span')].map((line) => [
      line.textContent,
      line.getAttribute('title'),
    ]);

  it('gives the last successful sync as day and time, with how long ago as its title', () => {
    expect(lines(sourceRow())).toEqual([
      ['day 2026-10-14T10:52:00.000Z', 'rel 2026-10-14T10:52:00.000Z'],
    ]);
  });

  it.each<[SourceRow['lastSync'], string]>([
    [{ kind: 'not_synced' }, 'Not synced'],
    [{ kind: 'not_connected' }, 'Not connected'],
    [{ kind: 'unavailable', provider: 'gitlab' }, "Sync isn't available for GitLab yet"],
  ])('reads %j as %s', (lastSync, text) => {
    expect(lines(sourceRow({ lastSync }))).toEqual([[text, null]]);
  });

  it('keeps the first line while a sync runs, and says so on the second', () => {
    expect(
      lines(sourceRow({ sync: { kind: 'in_flight', cancelling: false, canCancel: true } }))
    ).toEqual([
      ['day 2026-10-14T10:52:00.000Z', 'rel 2026-10-14T10:52:00.000Z'],
      ['Syncing…', null],
    ]);
    cleanup();
    expect(
      lines(sourceRow({ sync: { kind: 'in_flight', cancelling: true, canCancel: false } }))[1]
    ).toEqual(['Cancelling…', null]);
  });

  it('says the last attempt failed or was cancelled, with the reason as the title', () => {
    const stopped = (sync: SourceRow['sync']) =>
      lines(sourceRow({ lastSync: { kind: 'not_synced' }, sync }))[1];

    expect(
      stopped({
        kind: 'stopped',
        status: 'failed',
        reason: { kind: 'provider', text: 'Bad credentials' },
        canRetry: true,
      })
    ).toEqual(['Last attempt failed', 'Bad credentials']);
    cleanup();
    expect(
      stopped({
        kind: 'stopped',
        status: 'lost',
        reason: { kind: 'i18n', key: 'artifacts_reason_task_lost' },
        canRetry: false,
      })
    ).toEqual(['Last attempt failed', 'the gear stopped answering for this task']);
    cleanup();
    expect(
      stopped({ kind: 'stopped', status: 'cancelled', reason: null, canRetry: true })
    ).toEqual(['Last attempt cancelled', null]);
  });

  const syncRun = (overrides: Partial<NonNullable<SourceRow['syncRun']>> = {}) => ({
    runId: 'r-1',
    status: 'succeeded' as const,
    detail: '10269 pull requests, 9187 files, 3261 comments, 5000 commits',
    attempts: 1,
    createdAt: '2026-11-26T07:00:00Z',
    startedAt: '2026-11-26T07:00:00Z',
    finishedAt: '2026-11-26T07:13:00Z',
    ...overrides,
  });
  const status = (row: SourceRow) => {
    const trigger = cell('last_sync', row).container.querySelector('[data-sync-status]');
    return [trigger?.getAttribute('data-sync-status'), trigger?.textContent];
  };

  it.each<[Partial<NonNullable<SourceRow['syncRun']>>, string, string]>([
    [{}, 'succeeded', 'Synced10269 pull requests, 9187 files, 3261 comments, 5000 commits'],
    [
      { status: 'running', attempts: 2, detail: 'linking merge requests to files: 7495 of 10269 linked' },
      'running',
      'Syncing · attempt 2linking merge requests to files: 7495 of 10269 linked',
    ],
    [{ status: 'running', attempts: 1, detail: null }, 'running', 'Syncing'],
    [
      { status: 'partial', detail: 'partial -- linked 7495 of 10269, 2774 left' },
      'partial',
      'Partial · continues next attemptpartial -- linked 7495 of 10269, 2774 left',
    ],
    [
      { status: 'retrying', detail: 'the provider answered 502' },
      'retrying',
      'Attempt failed · will retrythe provider answered 502',
    ],
    [
      { status: 'failed', detail: 'attempt 1 never reported back (its lease ran out)' },
      'failed',
      'Failedattempt 1 never reported back (its lease ran out)',
    ],
    [{ status: 'cancelled', detail: null }, 'cancelled', 'Cancelled'],
  ])('shows the run %j as %s, with what it said', (overrides, state, text) => {
    expect(status(sourceRow({ syncRun: syncRun(overrides) }))).toEqual([state, text]);
  });

  it('says Cancelling… over the status while a cancel is asked for', () => {
    expect(
      status(
        sourceRow({
          sync: { kind: 'in_flight', cancelling: true, canCancel: false },
          syncRun: syncRun({ status: 'running', detail: null }),
        })
      )
    ).toEqual(['running', 'Cancelling…']);
  });

  it('opens the details: everything the run said, its tries and times, and the way to its task', async () => {
    const container = document.createElement('div');
    document.body.appendChild(container);
    vi.mocked(actions.openSyncRun).mockReset();
    const view = cell(
      'last_sync',
      sourceRow({
        syncRun: syncRun({ status: 'failed', attempts: 3, detail: 'attempt 1 never reported back' }),
      }),
      container
    );
    fireEvent.click(
      view.getByRole('button', { name: 'Last sync of acme/api: Failed. Show the details' })
    );
    const details = await waitFor(() => {
      const found = document.querySelector('[data-sync-details="r-1"]');
      if (!found) throw new Error('no details yet');
      return found as HTMLElement;
    });
    expect(within(details).getByText('attempt 1 never reported back')).toBeTruthy();
    expect(
      [...details.querySelectorAll('dt')].map((term) => [
        term.textContent,
        term.nextElementSibling?.textContent,
      ])
    ).toEqual([
      ['Tries', '3'],
      ['Started', 'day 2026-11-26T07:00:00.000Z'],
      ['Took', '13 min'],
      ['Finished', 'day 2026-11-26T07:13:00.000Z'],
    ]);
    fireEvent.click(within(details).getByRole('button', { name: 'Open the sync task' }));
    expect(actions.openSyncRun).toHaveBeenCalledWith('r-1');
    container.remove();
  });
});

describe('the Clone cell', () => {
  const lines = (row: SourceRow) =>
    [...cell('clone', row).container.querySelectorAll('span')].map((line) => line.textContent);

  it('says nothing when the clone status was not read', () => {
    expect(lines(sourceRow())).toEqual(['—']);
  });

  it('says a source nobody opened in an IDE was not opened yet', () => {
    expect(cell('clone', sourceRow({ clone: { kind: 'never' } })).container.textContent).toBe(
      'Not opened in an IDE yet'
    );
  });

  it('shows a clone with when and by what', () => {
    expect(
      lines(sourceRow({ clone: { kind: 'cloned', at: '2026-11-12T09:30:00Z', by: 'desktop' } }))
    ).toEqual(['Cloned', 'day 2026-11-12T09:30:00.000Z · desktop']);
  });

  // #1067: the session cloned a private source without its token.
  it('shows a failed clone with its cause and the action that fixes it, and the detail as its title', () => {
    const { container } = cell(
      'clone',
      sourceRow({
        clone: {
          kind: 'failed',
          at: '2026-11-12T09:30:00Z',
          by: 'ide_session',
          cause: 'connection_not_found',
          causeText: 'ignored',
          action: 'reconnect',
          actionText: 'ignored',
          detail: 'the host answered 401',
        },
      })
    );

    expect([...container.querySelectorAll('span')].map((line) => line.textContent)).toEqual([
      'Clone failed',
      'day 2026-11-12T09:30:00.000Z · IDE session',
      en.clone_cause_connection_not_found,
      en.clone_action_reconnect,
    ]);
    expect(container.querySelector('div')?.getAttribute('title')).toBe('the host answered 401');
  });

  it("falls back to the backend's sentences for a cause it has no words for", () => {
    expect(
      lines(
        sourceRow({
          clone: {
            kind: 'failed',
            at: null,
            by: null,
            cause: null,
            causeText: 'Something new went wrong.',
            action: null,
            actionText: 'Do the new thing.',
            detail: null,
          },
        })
      )
    ).toEqual(['Clone failed', 'Something new went wrong.', 'Do the new thing.']);
  });

  it('has a sentence for every cause and action the backend names', () => {
    const words = en as Record<string, string>;
    for (const cause of CLONE_CAUSES) expect(words[`clone_cause_${cause}`]).toBeTruthy();
    for (const action of CLONE_ACTIONS) expect(words[`clone_action_${action}`]).toBeTruthy();
    const clone = (keys: object) =>
      Object.keys(keys)
        .filter((key) => key.startsWith('clone_') || key === 'col_clone')
        .sort();
    expect(clone(ru)).toEqual(clone(en));
  });
});

describe('the Actions cell', () => {
  it("holds the row's menu", () => {
    cell('actions', sourceRow());

    expect(screen.getByRole('button', { name: 'Actions for api' })).toBeTruthy();
  });
});
