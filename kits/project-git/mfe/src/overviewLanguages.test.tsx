import { render } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { query } = vi.hoisted(() => ({ query: vi.fn() }));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => ({ languages: () => ({}) }) },
  useApiQuery: query,
  useSharedProperty: () => null,
  useTranslation: () => ({ language: 'en', t: (key: string) => key }),
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useStudioEventRefresh: () => undefined,
}));
vi.mock('./i18n', () => ({
  useActivityTranslations: () => ({
    loading: false,
    t: (key: string, params?: Record<string, string>) => (params?.names ? `${key}:${params.names}` : key),
  }),
}));
vi.mock('./init', () => ({ mfeApp: {} }));

import { OverviewLanguages } from './overviewLanguages';

const ok = (data: unknown) => ({
  data,
  isLoading: false,
  isError: false,
  isFetching: false,
  refetch: vi.fn(),
});
const share = (name: string, kind: string, bytes: number) => ({
  name,
  kind,
  bytes,
  files: 1,
  share: 0,
});

describe('OverviewLanguages', () => {
  beforeEach(() => query.mockReset());

  it("draws the project's code languages with percents, formats apart, and each repository's", () => {
    query.mockReturnValue(
      ok({
        total: 2,
        items: [
          {
            clone_url: 'https://h/a/web.git',
            full_path: 'a/web',
            state: 'counted',
            total_bytes: 3,
            languages: [share('TypeScript', 'programming', 2), share('Vue', 'markup', 1)],
          },
          {
            clone_url: 'https://h/a/api.git',
            full_path: 'a/api',
            state: 'never',
            total_bytes: 0,
            languages: [],
          },
        ],
        project: { languages: [
          share('TypeScript', 'programming', 2),
          share('Vue', 'markup', 1),
          share('JSON', 'data', 50),
        ] },
      })
    );
    render(<OverviewLanguages projectId="p1" />);
    const legend = [...document.querySelectorAll('[data-language]')].map(
      (li) => `${li.getAttribute('data-language')} ${li.querySelector('[data-language-percent]')?.textContent}`
    );
    expect(legend).toEqual(['TypeScript 66.7%', 'Vue 33.3%']);
    expect(document.querySelectorAll('[data-overview-languages] [role="img"]').length).toBe(2);
    expect(document.querySelector('[data-languages-formats]')?.textContent).toBe('languages_also:JSON');
    expect(document.querySelector('[data-repo-languages="a/web"]')?.textContent).toContain(
      'TypeScript 66.7% · Vue 33.3%'
    );
    expect(document.querySelector('[data-repo-languages="a/api"]')?.textContent).toContain('languages_repo_not_synced');
  });

  it("is a compact sidebar section: a heading, the bar, and each repository's folded away", () => {
    query.mockReturnValue(
      ok({
        total: 2,
        items: [
          { clone_url: 'u1', full_path: 'a/web', state: 'counted', total_bytes: 1, languages: [share('Go', 'programming', 1)] },
          { clone_url: 'u2', full_path: 'a/api', state: 'counted', total_bytes: 1, languages: [share('Go', 'programming', 1)] },
        ],
        project: { languages: [share('Go', 'programming', 2)] },
      })
    );
    render(<OverviewLanguages projectId="p1" />);
    const section = document.querySelector('section[data-overview-languages]');
    expect(section?.querySelector('h2')?.textContent).toBe('languages_title');
    expect(section?.querySelector('details [data-repo-languages="a/web"]')).toBeTruthy();
    expect(section?.querySelector('details')?.hasAttribute('open')).toBe(false);
  });

  it('says the languages come with the first sync', () => {
    query.mockReturnValue(
      ok({
        total: 1,
        items: [
          {
            clone_url: 'u',
            full_path: 'a/api',
            state: 'never',
            total_bytes: 0,
            languages: [],
          },
        ],
        project: { languages: [] },
      })
    );
    render(<OverviewLanguages projectId="p1" />);
    expect(document.querySelector('[data-languages-empty]')?.textContent).toBe('languages_not_synced');
  });

  it('draws nothing before the answer or without repositories', () => {
    query.mockReturnValue({
      data: undefined,
      isLoading: true,
      isError: false,
      isFetching: true,
      refetch: vi.fn(),
    });
    const view = render(<OverviewLanguages projectId="p1" />);
    expect(document.querySelector('[data-overview-languages]')).toBeNull();
    query.mockReturnValue(ok({ total: 0, items: [], project: { languages: [] } }));
    view.rerender(<OverviewLanguages projectId="p1" />);
    expect(document.querySelector('[data-overview-languages]')).toBeNull();
  });
});
