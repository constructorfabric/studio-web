/**
 * The project's languages on its Overview, as the Git kit's contribution to
 * the `project.overview.side` slot (the sidebar): a GitHub-style stacked bar
 * of the code the project's repositories hold, its top languages with
 * percents, the config and documentation formats named apart, and — folded,
 * where there is more than one — each repository's main languages.
 *
 * Counted by the server once per synced commit
 * (`GET /studio-artifact-ingest/v1/sources/languages`); read again when a run
 * ends, since a sync may have moved a repository to another commit. A project
 * with no repositories draws nothing; one whose repositories are not synced
 * yet says so.
 */

import React from 'react';
import { apiRegistry, useApiQuery, useSharedProperty, useTranslation } from '@gears-frontx/react';
import {
  anchorKitThemeOnShadowHost,
  isRunEndingFor,
  OverviewSideNote,
  OverviewSideSection,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  StudioMfeLifecycle,
  useStudioEventRefresh,
} from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { SourceLanguagesApiService } from './api/SourceLanguagesApiService';
import { useActivityTranslations } from './i18n';
import { mfeApp } from './init';
import { codeBar, formatPercent, otherKinds, type BarSegment } from './model/languages';
import styles from './overviewLanguages.module.css';

/** Counted per commit on the server: a minute is plenty, a run ending reads again. */
const LANGUAGES_FRESH_MS = 60_000;

type Text = ReturnType<typeof useActivityTranslations>['t'];

function LanguageBar({
  segments,
  t,
  locale,
  thin = false,
}: {
  segments: BarSegment[];
  t: Text;
  locale: string;
  thin?: boolean;
}) {
  return (
    <div className={thin ? `${styles.bar} ${styles.thin}` : styles.bar} role="img" aria-label={t('languages_bar')}>
      {segments.map((s) => (
        <span
          key={s.name ?? '\u0000other'}
          className={styles.segment}
          style={{ flexGrow: s.bytes, backgroundColor: s.color }}
          title={`${s.name ?? t('languages_other')} ${formatPercent(s, locale)}`}
          data-language-segment={s.name ?? 'other'}
        />
      ))}
    </div>
  );
}

function Legend({ segments, t, locale }: { segments: BarSegment[]; t: Text; locale: string }) {
  return (
    <ul className={styles.legend}>
      {segments.map((s) => (
        <li key={s.name ?? '\u0000other'} className={styles.legendItem} data-language={s.name ?? 'other'}>
          <span className={styles.dot} style={{ backgroundColor: s.color }} aria-hidden />
          <span className={styles.name}>{s.name ?? t('languages_other')}</span>
          <span className={styles.muted} data-language-percent>
            {formatPercent(s, locale)}
          </span>
        </li>
      ))}
    </ul>
  );
}

export function OverviewLanguages({ projectId }: { projectId: string }) {
  const { t, loading } = useActivityTranslations();
  const locale: string = useTranslation().language ?? 'en';
  const read = useApiQuery(apiRegistry.getService(SourceLanguagesApiService).languages({ projectId }), {
    staleTime: LANGUAGES_FRESH_MS,
  });
  useStudioEventRefresh(isRunEndingFor(projectId), () => void read.refetch());
  // Nothing to say before the answer, on an error (the Sources tab says
  // what is wrong with a repository), or without repositories.
  if (loading || !read.data || read.data.items.length === 0) return null;
  const { items } = read.data;
  const projectLanguages = read.data.project.languages;
  const counted = items.filter((i) => i.state === 'counted');
  const bar = codeBar(projectLanguages);
  const formats = otherKinds(projectLanguages);
  return (
    <OverviewSideSection title={t('languages_title')} data-overview-languages>
      {counted.length === 0 ? (
        <OverviewSideNote data-languages-empty>{t('languages_not_synced')}</OverviewSideNote>
      ) : (
        <div className={styles.body}>
          {bar.length > 0 ? (
            <>
              <LanguageBar segments={bar} t={t} locale={locale} />
              <Legend segments={bar} t={t} locale={locale} />
            </>
          ) : (
            <p className={styles.muted} data-languages-no-code>
              {t('languages_no_code')}
            </p>
          )}
          {formats.length > 0 && (
            <p className={styles.muted} data-languages-formats>
              {t('languages_also', { names: formats.join(', ') })}
            </p>
          )}
          {items.length > 1 && (
            <details className={styles.byRepo}>
              <summary className={styles.muted}>{t('languages_by_repo')}</summary>
              <ul className={styles.repos}>
                {items.map((item) => {
                  const repoBar = codeBar(item.languages, 3);
                  return (
                    <li key={item.clone_url} className={styles.repo} data-repo-languages={item.full_path}>
                      <span className={styles.repoName} title={item.full_path}>
                        {item.full_path}
                      </span>
                      {item.state !== 'counted' ? (
                        <span className={styles.muted}>{t('languages_repo_not_synced')}</span>
                      ) : repoBar.length === 0 ? (
                        <span className={styles.muted}>{t('languages_no_code')}</span>
                      ) : (
                        <span className={styles.repoLanguages}>
                          <LanguageBar segments={repoBar} t={t} locale={locale} thin />
                          <span className={styles.muted}>
                            {repoBar
                              .map((s) => `${s.name ?? t('languages_other')} ${formatPercent(s, locale)}`)
                              .join(' · ')}
                          </span>
                        </span>
                      )}
                    </li>
                  );
                })}
              </ul>
            </details>
          )}
        </div>
      )}
    </OverviewSideSection>
  );
}

function ProjectOverviewLanguages() {
  const project = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  if (typeof project !== 'string' || !project) return null;
  return <OverviewLanguages key={project} projectId={project} />;
}

class OverviewLanguagesLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, anchorKitThemeOnShadowHost(kitTheme));
  }

  protected renderContent(): React.ReactNode {
    return <ProjectOverviewLanguages />;
  }
}

export default new OverviewLanguagesLifecycle();
