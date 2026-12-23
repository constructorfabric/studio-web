import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('../../../../i18n', () => {
  const t = (key: string, params?: Record<string, string>) =>
    params ? `${key} ${JSON.stringify(params)}` : key;
  return { useSourcesText: () => t };
});

import type { SourceRow } from '../../../../model/sourceRows';
import { sourceRow } from '../../../../model/sourceRows.fixture';
import type { SourceRowActions } from '../../../../shared/useSourceRowActions';
import { SourceRowMenu } from './SourceRowMenu';

/** The menu draws what `sourceRowMenu` says and hands each item to the section's actions. */

const ROW = sourceRow();

const NAMES: Record<string, string> = { github: 'GitHub', gitlab: 'GitLab' };

const actions = (): SourceRowActions => ({
  connectionsRead: true,
  providerName: (provider) => NAMES[provider] ?? provider,
  syncNow: vi.fn(),
  cancelSync: vi.fn(),
  openSpecs: vi.fn(),
  openUploads: vi.fn(),
  changeShareMode: vi.fn(),
  changeBranch: vi.fn(async () => undefined),
  detach: vi.fn(),
  detaching: new Set<string>(),
  openSyncRun: vi.fn(),
});

async function openMenu(row: SourceRow, given: SourceRowActions) {
  render(<SourceRowMenu row={row} actions={given} />);
  fireEvent.click(screen.getByRole('button', { name: 'row_actions {"name":"api"}' }));
  return screen.findByRole('menu');
}

afterEach(() => vi.restoreAllMocks());

describe('the row menu', () => {
  it('lists Sync now, Open specs, Open in, Change branch and, after a separator, Disconnect', async () => {
    const menu = await openMenu(ROW, actions());
    const items = within(menu).getAllByRole('menuitem');
    expect(items.map((item) => item.textContent)).toEqual([
      'menu_sync_now',
      'menu_open_specs',
      'menu_open_in {"provider":"GitHub"}',
      'menu_change_branch',
      'menu_disconnect',
    ]);
    expect(items[4].getAttribute('aria-disabled')).not.toBe('true');
    expect(within(menu).getByRole('separator')).toBeTruthy();
  });

  it('Disconnect asks first, naming what goes, and detaches only on confirmation', async () => {
    const given = actions();
    const menu = await openMenu(ROW, given);
    fireEvent.click(within(menu).getByText('menu_disconnect'));
    const dialog = await screen.findByRole('alertdialog');
    expect(within(dialog).getByText('detach_body {"name":"acme/api"}')).toBeTruthy();
    expect(given.detach).not.toHaveBeenCalled();
    fireEvent.click(within(dialog).getByText('detach_confirm'));
    expect(given.detach).toHaveBeenCalledWith(expect.objectContaining({ fullPath: 'acme/api' }));
  });

  it('Change branch saves a branch name and refuses one git would not take', async () => {
    const given = actions();
    const menu = await openMenu(ROW, given);
    fireEvent.click(within(menu).getByText('menu_change_branch'));
    const dialog = await screen.findByRole('dialog');
    const input = within(dialog).getByRole('textbox');
    const save = within(dialog).getByText('branch_save').closest('button') as HTMLButtonElement;
    fireEvent.change(input, { target: { value: 'feature one' } });
    expect(within(dialog).getByText('branch_invalid')).toBeTruthy();
    expect(save.disabled).toBe(true);
    fireEvent.change(input, { target: { value: ' release/2026-11 ' } });
    expect(save.disabled).toBe(false);
    fireEvent.click(save);
    await waitFor(() =>
      expect(given.changeBranch).toHaveBeenCalledWith(expect.objectContaining({ fullPath: 'acme/api' }), 'release/2026-11')
    );
  });

  it('a running detach reads Detaching… and cannot be asked twice', async () => {
    const given = { ...actions(), detaching: new Set([ROW.id]) };
    const menu = await openMenu(ROW, given);
    const item = within(menu).getByText('menu_detaching');
    expect(item.closest('[role="menuitem"]')?.getAttribute('aria-disabled')).toBe('true');
  });

  it('Sync now retries a stopped run that can be retried', async () => {
    const given = actions();
    const stopped = { kind: 'stopped', status: 'failed', reason: null, canRetry: true } as const;
    const menu = await openMenu(sourceRow({ sync: stopped }), given);
    fireEvent.click(within(menu).getByText('menu_sync_now'));
    expect(given.syncNow).toHaveBeenCalledWith(expect.objectContaining({ fullPath: 'acme/api' }), true);
  });

  it('Cancel sync stops a sync in flight', async () => {
    const given = actions();
    const inFlight = { kind: 'in_flight', cancelling: false, canCancel: true } as const;
    const menu = await openMenu(sourceRow({ sync: inFlight }), given);
    fireEvent.click(within(menu).getByText('menu_cancel_sync'));
    expect(given.cancelSync).toHaveBeenCalledWith(expect.objectContaining({ fullPath: 'acme/api' }));
  });

  it.each([
    ['cancelling', sourceRow({ sync: { kind: 'in_flight', cancelling: true, canCancel: false } }), true, 'sync_cancelling'],
    ['requesting', sourceRow({ sync: { kind: 'in_flight', cancelling: false, canCancel: false } }), true, 'sync_requesting'],
    ['not_connected', sourceRow({ lastSync: { kind: 'not_connected' } }), true, 'sync_not_connected'],
    [
      'unavailable',
      sourceRow({ provider: 'gitlab', lastSync: { kind: 'unavailable', provider: 'gitlab' } }),
      true,
      'sync_unavailable {"provider":"GitLab"}',
    ],
    ['connections_unread', sourceRow(), false, 'sync_connections_unread'],
  ] as const)('a sync item disabled as %s says so in its title', async (_reason, row, connectionsRead, title) => {
    const menu = await openMenu(row, { ...actions(), connectionsRead });
    const [item] = within(menu).getAllByRole('menuitem');
    expect(item.getAttribute('aria-disabled')).toBe('true');
    expect(item.getAttribute('title')).toBe(title);
  });

  it('a sync item that cannot be used says why, and does nothing', async () => {
    const given = actions();
    const menu = await openMenu(
      sourceRow({ provider: 'gitlab', lastSync: { kind: 'unavailable', provider: 'gitlab' } }),
      given
    );
    const item = within(menu).getByText('menu_sync_now').closest('[role="menuitem"]');
    expect(item?.getAttribute('aria-disabled')).toBe('true');
    expect(item?.getAttribute('title')).toBe('sync_unavailable {"provider":"GitLab"}');
    fireEvent.click(within(menu).getByText('menu_sync_now'));
    expect(given.syncNow).not.toHaveBeenCalled();
  });

  it('Open specs asks for the specs of the row', async () => {
    const given = actions();
    const menu = await openMenu(ROW, given);
    fireEvent.click(within(menu).getByText('menu_open_specs'));
    expect(given.openSpecs).toHaveBeenCalledWith(expect.objectContaining({ fullPath: 'acme/api' }));
  });

  it('offers no Open specs where no tab claims a source, as with its kit off', async () => {
    const menu = await openMenu(ROW, { ...actions(), openSpecs: null });
    expect(within(menu).queryByText('menu_open_specs')).toBeNull();
  });

  it("Open in opens the repository's page in a new tab, without the opener", async () => {
    const open = vi.spyOn(window, 'open').mockReturnValue(null);
    const menu = await openMenu(ROW, actions());
    fireEvent.click(within(menu).getByText('menu_open_in {"provider":"GitHub"}'));
    expect(open).toHaveBeenCalledWith('https://github.com/acme/api', '_blank', 'noopener,noreferrer');
  });
});
