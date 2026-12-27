import { cleanup, render } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import en from './i18n/en.json';
import ru from './i18n/ru.json';
import type { SourcesFooter as FooterCounts } from '../model/sourceRows';

/** What another kit says its column adds up to, as it says it. */
const SPECS = (count: number) => (count === 1 ? '1 spec from sources' : `${count} specs from sources`);

/** The Sources footer: the whole project's counts, missing ones as missing (#688), and each other kit's sum. */

const { dictionary } = vi.hoisted(() => ({
  dictionary: { current: { words: {} as Record<string, string>, language: 'en' } },
}));

vi.mock('../../i18n', async () => {
  const { screenText } = await import('@constructor-studio/mfe-shared');
  return {
    useSourcesText: () =>
      screenText(
        (key, params) =>
          (dictionary.current.words[key] ?? key).replace(/\{(\w+)\}/g, (match, name: string) =>
            params?.[name] !== undefined ? String(params[name]) : match
          ),
        dictionary.current.language
      ),
  };
});

import { SourcesFooter } from './SourcesFooter';

function footer(counts: FooterCounts, language: 'en' | 'ru' = 'en') {
  dictionary.current = { words: language === 'en' ? en : ru, language };
  return render(<SourcesFooter footer={counts} />).container.textContent;
}

describe('SourcesFooter', () => {
  afterEach(cleanup);

  it("counts the sources, each other kit's sum and the open pull requests", () => {
    expect(footer({ sources: 3, summaries: [SPECS(12)], openPullRequests: 2 })).toBe(
      '3 sources · 12 specs from sources · 2 open pull requests'
    );
  });

  it('says one in the singular', () => {
    expect(footer({ sources: 1, summaries: [SPECS(1)], openPullRequests: 1 })).toBe(
      '1 source · 1 spec from sources · 1 open pull request'
    );
  });

  it('takes the Russian forms for a few and for many', () => {
    expect(footer({ sources: 3, summaries: [], openPullRequests: 2 }, 'ru')).toBe(
      '3 источника · 2 открытых пул-реквеста'
    );
    cleanup();
    expect(footer({ sources: 5, summaries: [], openPullRequests: 0 }, 'ru')).toBe(
      '5 источников · 0 открытых пул-реквестов'
    );
  });

  it("says each other kit's sum, in their order, between the sources and the pull requests", () => {
    expect(footer({ sources: 2, summaries: ['4 specs from sources', '9 tests'], openPullRequests: 1 })).toBe(
      '2 sources · 4 specs from sources · 9 tests · 1 open pull request'
    );
  });

  it('says how many repositories never synced, or that all did', () => {
    dictionary.current = { words: en, language: 'en' };
    const counts = { sources: 3, summaries: [SPECS(12)], openPullRequests: 2 };
    expect(
      render(<SourcesFooter footer={counts} synced={{ repositories: 3, neverSynced: 2 }} />).container.textContent
    ).toBe('3 sources · 12 specs from sources · 2 open pull requests · 2 never synced');
    cleanup();
    expect(
      render(<SourcesFooter footer={counts} synced={{ repositories: 3, neverSynced: 0 }} />).container.textContent
    ).toBe('3 sources · 12 specs from sources · 2 open pull requests · all synced');
    cleanup();
    // Uploaded files alone: nothing to sync, nothing said about syncing.
    expect(
      render(<SourcesFooter footer={counts} synced={{ repositories: 0, neverSynced: 0 }} />).container.textContent
    ).toBe('3 sources · 12 specs from sources · 2 open pull requests');
  });

  it('never says all synced beside a row that is syncing or could not be cloned', () => {
    dictionary.current = { words: en, language: 'en' };
    const counts = { sources: 1, summaries: [SPECS(0)], openPullRequests: 0 };
    expect(
      render(
        <SourcesFooter footer={counts} synced={{ repositories: 1, neverSynced: 0, syncing: 1, cloneFailed: 1 }} />
      ).container.textContent
    ).toBe('1 source · 0 specs from sources · 0 open pull requests · 1 syncing · 1 could not be cloned');
  });

  it('takes the Russian forms of never synced', () => {
    dictionary.current = { words: ru, language: 'ru' };
    expect(
      render(
        <SourcesFooter footer={{ sources: 1, summaries: [SPECS(0)], openPullRequests: 0 }} synced={{ repositories: 1, neverSynced: 1 }} />
      ).container.textContent
    ).toContain('1 ни разу не синхронизирован');
  });

  it('says the pull requests could not be read, never zero', () => {
    expect(footer({ sources: 0, summaries: [], openPullRequests: null })).toBe(
      '0 sources · Pull request activity unavailable'
    );
  });
});
