import { afterEach, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { ReviewPage } from './ReviewPage';
import { PullScreen } from './PullScreen';
import { outcome, safeLink } from '../../model/links';

const { client, write } = vi.hoisted(() => {
  const write = vi.fn();
  return {
    write,
    client: {
      get: vi.fn(),
      diff: vi.fn(),
      list: vi.fn(),
      policy: () => ({ fetch: write }),
      change: () => ({ fetch: write }),
    },
  };
});
vi.mock('@gears-frontx/react', () => ({
  apiRegistry: { getService: () => client },
  useAppDispatch: () => vi.fn(),
  useAppSelector: () => ({ project: 'demo', filter: 'all' }),
}));
vi.mock('../../api/PullApi', () => ({ PullApi: class {} }));
vi.mock('../../slices/filter', () => ({ chooseFilter: vi.fn() }));
vi.mock('../../i18n', () => ({ usePullText: () => ({ t: (key: string) => key }) }));
vi.mock('@gears-frontx/ui-kit', () => ({
  Button: 'button',
  Input: 'input',
  Badge: 'span',
  Skeleton: 'div',
  DataGrid: 'div',
}));
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});
const target = { project_id: 'demo', source: 'app', number: 8 };
const pr = {
  ...target,
  title: 'Add parser',
  state: 'open',
  sha: 'a'.repeat(40),
  provider: 'gitea',
  url: 'https://example.test/org/app/pulls/8',
  discussion: { reviews: [], comments: [] },
};
function setup(enabled: boolean) {
  client.get.mockReturnValue({ fetch: async () => ({ result: pr, merge_through_studio: enabled }) });
  client.diff.mockReturnValue({
    fetch: async () => ({
      result: { sha: pr.sha, diff: { files: [{ path: 'parser.ts', additions: 3, deletions: 1 }] } },
    }),
  });
  render(<ReviewPage target={target} />);
}
it('keeps a disabled merge and an explicit host link', async () => {
  setup(false);
  await screen.findByText('parser.ts');
  expect(screen.getByRole('button', { name: 'merge' }).hasAttribute('disabled')).toBe(true);
  expect(screen.getByText('host gitea').getAttribute('href')).toBe(pr.url);
  expect(write).not.toHaveBeenCalled();
});
it('sends the reviewed revision and displays a host refusal', async () => {
  write.mockRejectedValueOnce(new Error('approval required'));
  setup(true);
  fireEvent.click(await screen.findByRole('button', { name: 'merge' }));
  expect((await screen.findByRole('alert')).textContent).toContain('approval required');
  expect(write).toHaveBeenCalledWith(expect.objectContaining({ ...target, sha: pr.sha, style: 'merge' }));
});
it('lists available sources even when no requests exist', async () => {
  client.list.mockReturnValue({
    fetch: async () => ({
      result: { items: [], sources: [{ repo: 'org/app', source: 'app' }], unavailable: [] },
      can_manage: false,
    }),
  });
  render(<PullScreen project="demo" />);
  await waitFor(() => expect(screen.getByText('org/app')).toBeTruthy());
  expect(screen.getByText('empty')).toBeTruthy();
  expect(screen.getByRole('checkbox', { hidden: true }).hasAttribute('disabled')).toBe(true);
});
it('distinguishes failed and missing checks and ignores unsafe URLs', () => {
  expect(outcome(null)).toBe('unknown');
  expect(outcome([{ name: 'test', state: 'failure' }])).toBe('failed');
  expect(safeLink('javascript:void(0)')).toBeUndefined();
});

it.each([false, true])('shows host protection and gates approval changes (admin %s)', async (can_manage) => {
  client.list.mockReturnValue({
    fetch: async () => ({
      can_manage,
      result: {
        items: [],
        unavailable: [],
        sources: [
          { repo: 'org/app', source: 'app', protection: { branch: 'main', restricted: true, required_approvals: 2 } },
        ],
      },
    }),
  });
  render(<PullScreen project="demo" />);
  await screen.findByText('org/app · main');
  expect(screen.getByText(/protectedBranch.*2/)).toBeTruthy();
  if (!can_manage) {
    expect(screen.queryByText('protect')).toBeNull();
    return;
  }
  fireEvent.change(screen.getByLabelText('approvals'), { target: { value: '3' } });
  fireEvent.click(screen.getByText('protect'));
  await waitFor(() => expect(write).toHaveBeenCalledWith({ project_id: 'demo', source: 'app', required_approvals: 3 }));
});
