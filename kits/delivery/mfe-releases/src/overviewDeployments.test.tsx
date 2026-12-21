import { fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { query, openScreen } = vi.hoisted(() => ({ query: vi.fn(), openScreen: vi.fn() }));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => ({ projectPath: (params: unknown) => params }) },
  useApiQuery: query,
  useMfeBridge: () => null,
  useSharedProperty: () => null,
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  openScreen,
  useStudioEventRefresh: () => undefined,
}));
vi.mock('./i18n', () => ({
  useReleasesTranslations: () => ({
    loading: false,
    t: (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key),
  }),
}));
vi.mock('./init', () => ({ mfeApp: {} }));

import { OverviewDeployments } from './overviewDeployments';

const ok = (data: unknown) => ({ data, isLoading: false, isError: false, isFetching: false, refetch: vi.fn() });

describe('OverviewDeployments', () => {
  beforeEach(() => {
    query.mockReset();
    openScreen.mockReset();
  });

  it('lists each environment with its latest deploy, and links to Releases', () => {
    query.mockReturnValue(
      ok({
        targets: {
          environments: [
            { environment: { id: 'e1', name: 'dev' }, namespace: 'p-dev' },
            { environment: { id: 'e2', name: 'prod' }, namespace: 'p-prod' },
          ],
          bindings: [],
        },
        deployments: {
          items: [{ id: 'd1', environment_id: 'e1', state: 'succeeded', chart_version: '1.2.0', requested_at: new Date().toISOString() }],
          total: 1,
        },
      })
    );
    render(<OverviewDeployments projectId="p1" />);
    expect(query.mock.calls[0][0]).toEqual({ projectId: 'p1', include: 'targets,deployments' });
    expect(screen.getByRole('heading', { name: 'overview_deploys_title' })).toBeTruthy();
    const dev = document.querySelector('[data-environment="dev"]');
    expect(dev?.querySelector('[data-deploy-state]')?.getAttribute('data-deploy-state')).toBe('succeeded');
    expect(dev?.textContent).toContain('1.2.0');
    expect(document.querySelector('[data-environment="prod"] [data-deploy-state]')?.getAttribute('data-deploy-state')).toBe('never');
    fireEvent.click(screen.getByRole('button', { name: 'overview_deploys_open' }));
    expect(openScreen).toHaveBeenCalledWith(null, '/releases');
  });

  it('says so when the project has nowhere to deploy, and draws nothing before the answer', () => {
    query.mockReturnValue({ data: undefined, isLoading: true, isError: false, isFetching: true, refetch: vi.fn() });
    const view = render(<OverviewDeployments projectId="p1" />);
    expect(document.querySelector('[data-overview-deployments]')).toBeNull();
    query.mockReturnValue(ok({ targets: { environments: [], bindings: [] }, deployments: { items: [], total: 0 } }));
    view.rerender(<OverviewDeployments projectId="p1" />);
    expect(document.querySelector('[data-deploys-empty]')?.textContent).toBe('overview_deploys_none');
  });
});
