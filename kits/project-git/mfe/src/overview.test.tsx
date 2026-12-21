import { fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { query, openScreen } = vi.hoisted(() => ({ query: vi.fn(), openScreen: vi.fn() }));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => ({ activity: () => ({}) }) },
  useApiQuery: query,
  useMfeBridge: () => null,
  useSharedProperty: () => null,
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  openScreen,
}));
vi.mock('./i18n', () => ({
  useActivityTranslations: () => ({
    loading: false,
    t: (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key),
  }),
}));
vi.mock('./init', () => ({ mfeApp: {} }));

import { RecentActivity } from './overview';

const ok = (data: unknown) => ({ data, isLoading: false, isError: false, isFetching: false, refetch: vi.fn() });
const event = (id: string, kind: 'check' | 'comment', recorded: string | null) => ({
  id,
  kind,
  event: kind === 'check' ? 'Checked' : 'Commented',
  subject: `doc-${id}.md`,
  by: 'ada',
  recorded,
});

describe('RecentActivity', () => {
  beforeEach(() => {
    query.mockReset();
    openScreen.mockReset();
  });

  it('lists the latest five as rows: an icon for the kind, what and to what, who, how long ago', () => {
    const at = new Date(Date.now() - 3 * 3_600_000).toISOString();
    query.mockReturnValue(
      ok({ items: ['1', '2', '3', '4', '5', '6'].map((id, i) => event(id, i % 2 ? 'comment' : 'check', i === 1 ? null : at)), total: 6 })
    );
    render(<RecentActivity projectId="p1" />);
    expect(screen.getByRole('heading', { name: 'recent_activity' })).toBeTruthy();
    const rows = document.querySelectorAll('[data-activity-item]');
    expect(rows).toHaveLength(5);
    const first = rows[0];
    expect(first.querySelector('[data-kind]')?.getAttribute('data-kind')).toBe('check');
    expect(first.textContent).toContain('Checked');
    expect(first.textContent).toContain('doc-1.md');
    expect(first.textContent).toContain('ada');
    expect(first.querySelector('time')?.textContent).toBe('activity_ago {"ago":"3 h"}');
    // An undated row says no time rather than a wrong one.
    expect(rows[1].querySelector('time')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'open_activity' }));
    expect(openScreen).toHaveBeenCalledWith(null, '/projects/activity');
  });

  it('draws nothing for an empty or unreadable feed', () => {
    query.mockReturnValue(ok({ items: [], total: 0 }));
    const view = render(<RecentActivity projectId="p1" />);
    expect(document.querySelector('[data-overview-recent]')).toBeNull();
    query.mockReturnValue({ data: undefined, isLoading: false, isError: true, isFetching: false, refetch: vi.fn() });
    view.rerender(<RecentActivity projectId="p1" />);
    expect(document.querySelector('[data-overview-recent]')).toBeNull();
  });
});
