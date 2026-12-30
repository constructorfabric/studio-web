// @vitest-environment node
import { describe, expect, it, vi } from 'vitest';
import { TEXT_SEARCH_FILTER_KEY } from '@constructor-studio/mfe-shared/grid';
import type { VendorSnapshot } from '../api/types';
import { SERVER_PAGE_MAX, loadSnapshots, readAll, serverCanAnswer } from './list';

const snap = (i: number, patch: Partial<VendorSnapshot> = {}): VendorSnapshot => ({
  run_id: `r${i}`,
  status: 'succeeded',
  source_connection_id: 'gh',
  source_repository: `frontend/app${i}`,
  git_ref: 'main',
  target_tenant: 'company',
  target_connection_id: 'gitea',
  target_repository: `glasshouse/app${i}`,
  label: `App${i}`,
  private: true,
  requested_by: 'me',
  created_at: `2026-12-01T10:${String(i).padStart(2, '0')}:00Z`,
  ...patch,
});

describe('the snapshots list, read for the grid', () => {
  it('asks the server for the page itself when nothing is searched and the order is newest first', async () => {
    const read = vi.fn(async (offset: number) => ({ items: [snap(offset + 1), snap(offset + 2)], total: 60 }));
    const page = await loadSnapshots(
      { pagination: { page: 3, limit: 25 }, order: [{ column: 'when', direction: 'desc' }] },
      read
    );
    expect(read).toHaveBeenCalledWith(50, 25);
    expect(page.total).toBe(60);
    // Newest first, each row named by its run.
    expect(page.results.map((r) => r.id)).toEqual(['r52', 'r51']);
  });

  it('reads every snapshot to search or sort, then pages here', async () => {
    const all = Array.from({ length: 30 }, (_, i) => snap(i + 1));
    const read = vi.fn(async (offset: number, limit: number) => ({ items: all.slice(offset, offset + limit), total: all.length }));
    const searched = await loadSnapshots(
      { pagination: { page: 1, limit: 25 }, filters: { [TEXT_SEARCH_FILTER_KEY]: { value: 'app2' } } },
      read
    );
    expect(read).toHaveBeenCalledWith(0, SERVER_PAGE_MAX);
    // app2, app20..app29
    expect(searched.total).toBe(11);

    const sorted = await loadSnapshots(
      { pagination: { page: 2, limit: 25 }, order: [{ column: 'source', direction: 'asc' }] },
      read
    );
    expect(sorted.total).toBe(30);
    expect(sorted.results).toHaveLength(5);
  });

  it('knows what the server answers by itself', () => {
    expect(serverCanAnswer({})).toBe(true);
    expect(serverCanAnswer({ order: [{ column: 'when', direction: 'asc' }] })).toBe(false);
    expect(serverCanAnswer({ filters: { [TEXT_SEARCH_FILTER_KEY]: { value: '  ' } } })).toBe(true);
  });

  it('reads all the pages there are, and stops at the last', async () => {
    const read = vi.fn(async (offset: number) => ({
      items: Array.from({ length: offset === 0 ? SERVER_PAGE_MAX : 3 }, (_, i) => snap(i)),
      total: SERVER_PAGE_MAX + 3,
    }));
    expect(await readAll(read)).toHaveLength(SERVER_PAGE_MAX + 3);
    expect(read).toHaveBeenCalledTimes(2);
  });
});
