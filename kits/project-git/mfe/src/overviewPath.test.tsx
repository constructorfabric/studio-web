import { render } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { query } = vi.hoisted(() => ({ query: vi.fn() }));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => ({ status: () => ({}) }) },
  useApiQuery: query,
  useMfeBridge: () => null,
  // The shared path strip's own dictionary: its words as `path.<key>`.
  useScreenTranslations: () => ({ isLoaded: true }),
  useTranslation: () => ({ language: 'en', t: (key: string) => `path.${key.split(':').pop()}` }),
  useSharedProperty: () => null,
}));
vi.mock('./init', () => ({ mfeApp: {} }));

import { OverviewPath } from './overviewPath';

const ok = (data: unknown) => ({ data, isLoading: false, isError: false, isFetching: false, refetch: vi.fn() });
const stage = (id: string, number: number, state: string, focus = false) => ({
  id,
  number,
  state,
  cause: `${id} says so.`,
  tab: 'sources',
  focus,
});

describe('OverviewPath', () => {
  beforeEach(() => query.mockReset());

  it("draws the server's stages, the focused one's cause beneath", () => {
    query.mockReturnValue(ok({ stages: [stage('sources', 1, 'done'), stage('build', 6, 'failed', true)] }));
    render(<OverviewPath projectId="p1" />);
    const chips = [...document.querySelectorAll('[data-stage]')].map((c) => c.getAttribute('data-stage'));
    expect(chips).toEqual(['sources', 'build']);
    expect(document.querySelector('[data-stage-detail]')?.textContent).toContain('build says so.');
  });

  it("says an older status's own steps when the server sends no stages", () => {
    query.mockReturnValue(
      ok({ path: [{ step: 'repos', state: 'done', flow: 'done', status: '1 repository, synced.' }] })
    );
    render(<OverviewPath projectId="p1" />);
    expect(document.querySelector('[data-stage="sources"]')).toBeTruthy();
  });

  it('draws nothing before the status is read, or with no path at all', () => {
    query.mockReturnValue({ data: undefined, isLoading: true, isError: false, isFetching: true, refetch: vi.fn() });
    const view = render(<OverviewPath projectId="p1" />);
    expect(document.querySelector('[data-overview-path]')).toBeNull();
    query.mockReturnValue(ok({ stages: [], path: [] }));
    view.rerender(<OverviewPath projectId="p1" />);
    expect(document.querySelector('[data-overview-path]')).toBeNull();
  });
});
