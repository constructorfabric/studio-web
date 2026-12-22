/**
 * Project › Activity: what happened in the project, readable at a glance.
 *
 * A header (its "about" line; how many comments and checks are its chips), a
 * summary of the last week — comments and checks, the most discussed
 * documents, the most active people — and the list, one row per thing that
 * happened to one document on one day: "12 comments on !10415 Add the parser"
 * in `g/app`, who took part, when. A row opens in place to its events, each
 * comment with its opening words and a link to it. A day's checks are one row
 * ("220 documents checked"), as the prototype's run was.
 *
 * Comments by automation accounts (CI bots, apps, project access tokens) are
 * left out unless "Show bots" is on: on a busy repository they were most of
 * the rows. The folding is `model/activity.ts`; the documents' titles, the
 * bot flag and the comments' words are the gear's
 * (`GET /studio-artifact-ingest/v1/activity`, `artifact_ingest/activity.rs`),
 * which also serves the same read to agents (MCP `project_activity`).
 *
 * The list is the kit's DataGrid, the way Specs draws its list (#1076):
 * search, the kind and bots filters, header sort, pages, its own empty
 * states. The search, the kind and the sort live in the address (`act.`).
 *
 * The gear answers the feed a page at a time, newest first (#1077). The
 * screen reads pages until they cover the summary's week, then shows what it
 * holds of the feed's total and reads older pages on "Show older"; the
 * counts, the filters and the search are over what it holds.
 */

import React, { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import {
  Badge,
  Button,
  filterTagGroup,
  filterToggle,
  useDataGrid,
  type DataGridFiltersPluginApi,
  type DataGridLoadContext,
  type DataGridTableColumn,
} from '@gears-frontx/ui-kit';
import {
  errorMessage,
  projectPlaceOf,
  pullRequestAddress,
  readListState,
  refusalText,
  type ScreenText,
} from '@constructor-studio/mfe-shared';
import {
  GridAddress,
  GridClearFilters,
  GridEmpty,
  GridFailed,
  ListGrid,
  createGridCells,
  pageOfRows,
  shownRows,
  tagGroupChoice,
  useLocalGridReload,
  writeGridAddress,
} from '@constructor-studio/mfe-shared/grid';
import { ActivityApiService } from '../../api/ActivityApiService';
import type { ActivityDocument, ActivityEvent, ActivityFeed } from '../../api/types';
import {
  KIND_CHOICES,
  PEOPLE_SHOWN,
  RUN_SHOWN,
  SUMMARY_DAYS,
  countOf,
  dayOf,
  isFailed,
  isKindChoice,
  isMergeRequest,
  keptEvents,
  numberOf,
  recordedAt,
  repoName,
  searchText,
  shownKind,
  summaryOf,
  threadsOf,
  type ActivitySummary,
  type ActivityThread,
  type KindChoice,
} from '../../model/activity';
import { PageLoading, ProjectPage } from '@constructor-studio/mfe-shared/page';
import styles from '../Screen.module.css';

const errText = (e: unknown) => refusalText(e) ?? errorMessage(e);

/** Where the list keeps its search, kind and sort in the address. */
const ADDRESS_PREFIX = 'act.';
/** The kind filter's key, in the grid and in the address (`act.f.kind`). */
const KIND_FILTER = 'kind';
/** The "Show bots" toggle's key. */
const BOTS_FILTER = 'bots';
const ADDRESS_FILTERS = [KIND_FILTER] as const;

/** "3 h ago", in the screen's language; the full instant is on hover. */
export function relTime(iso: string | null | undefined, language: string, now = Date.now()): string {
  const at = Date.parse(iso ?? '');
  if (Number.isNaN(at)) return '—';
  const seconds = Math.round((at - now) / 1000);
  const rtf = new Intl.RelativeTimeFormat(language, { numeric: 'auto' });
  const abs = Math.abs(seconds);
  if (abs < 60) return rtf.format(seconds, 'second');
  if (abs < 3600) return rtf.format(Math.round(seconds / 60), 'minute');
  if (abs < 86_400) return rtf.format(Math.round(seconds / 3600), 'hour');
  if (abs < 30 * 86_400) return rtf.format(Math.round(seconds / 86_400), 'day');
  return new Date(at).toLocaleDateString(language);
}

/** "today", "yesterday", or the date, in the screen's language. */
export function dayLabel(iso: string | null | undefined, language: string, now = Date.now()): string {
  const day = dayOf(iso);
  if (!day) return '—';
  const today = dayOf(new Date(now).toISOString());
  const yesterday = dayOf(new Date(now - 86_400_000).toISOString());
  const rtf = new Intl.RelativeTimeFormat(language, { numeric: 'auto' });
  if (day === today) return rtf.format(0, 'day');
  if (day === yesterday) return rtf.format(-1, 'day');
  const at = new Date(Date.parse(iso ?? ''));
  const sameYear = at.getFullYear() === new Date(now).getFullYear();
  return at.toLocaleDateString(language, { day: 'numeric', month: 'short', ...(sameYear ? {} : { year: 'numeric' }) });
}

function clock(iso: string, language: string): string {
  return new Date(Date.parse(iso)).toLocaleTimeString(language, { hour: '2-digit', minute: '2-digit' });
}

function When({ iso, language }: { iso: string | null | undefined; language: string }) {
  const at = Date.parse(iso ?? '');
  return (
    <span className={styles.sub} title={Number.isNaN(at) ? undefined : new Date(at).toLocaleString(language)}>
      {relTime(iso, language)}
    </span>
  );
}

/** The kind filter's choice; none chosen is everything. */
export function kindOf(filters: DataGridLoadContext['filters']): KindChoice {
  const chosen = tagGroupChoice(filters?.[KIND_FILTER]);
  return isKindChoice(chosen) ? chosen : 'all';
}

/** Whether "Show bots" is on. */
export function botsShown(filters: DataGridLoadContext['filters']): boolean {
  return filters?.[BOTS_FILTER]?.value === true;
}

const LOCAL_OPTIONS = {
  search: searchText,
  compare: {
    when: (a: ActivityThread, b: ActivityThread) => recordedAt({ recorded: a.latest }) - recordedAt({ recorded: b.latest }),
  },
};

interface ActivityCells {
  t: ScreenText;
  language: string;
  /** The row opened to its events, under it. */
  opened: string | null;
  toggle: (id: string) => void;
}

const [ActivityCellsProvider, useActivityCells] = createGridCells<ActivityCells>('Activity');

/** "PR", "MR", "Issue", "Doc": what a row is about, at the start of its line. */
const KindTag: React.FC<{ row: ActivityThread; t: ScreenText }> = ({ row, t }) => {
  const doc = row.document;
  const key =
    row.kind === 'check'
      ? 'tag_check'
      : isMergeRequest(doc)
        ? 'tag_merge_request'
        : doc
          ? `tag_${doc.kind}`
          : 'tag_comment';
  return (
    <Badge variant="outline" className={styles.kindTag} data-activity-kind={doc?.kind ?? row.kind}>
      {t(key)}
    </Badge>
  );
};

/** A document's number and title, linked to it where it lives. */
const DocumentName: React.FC<{ doc: ActivityDocument; fallback: string }> = ({ doc, fallback }) => {
  const number = numberOf(doc);
  // A target the sync did not keep has a number and no title: the number says it.
  const title = doc.title || (number ? '' : fallback);
  const text = (
    <>
      {number && <span className={styles.docNumber}>{number}</span>}
      {title && <span className={styles.docTitle}>{title}</span>}
    </>
  );
  // A pull request opens for review in the project on screen; anything else where it lives.
  const place = projectPlaceOf(window.location.search);
  const url =
    doc.kind === 'pull_request' && doc.repo && doc.number && place
      ? pullRequestAddress(place, { repo: doc.repo, number: doc.number })
      : doc.url;
  return url ? (
    <a className={styles.docLink} href={url} target="_blank" rel="noreferrer noopener" title={title || number} data-activity-document={doc.id}>
      {text}
    </a>
  ) : (
    <span className={styles.docLink} title={title || number} data-activity-document={doc.id}>
      {text}
    </span>
  );
};

const WhatCell: React.FC<{ item: ActivityThread }> = ({ item }) => {
  const { t, opened, toggle } = useActivityCells();
  const open = opened === item.id;
  const n = item.events.length;
  const doc = item.document;
  const checks = item.kind === 'check';
  const newest = item.events[0];
  const repo = repoName(doc?.repo);
  const said = !checks ? item.events.find((e) => e.text)?.text : null;
  return (
    <div className={styles.thread} data-activity-row={item.id}>
      <div className={styles.headline}>
        <KindTag row={item} t={t} />
        {doc ? (
          <DocumentName doc={doc} fallback={newest.subject} />
        ) : checks ? (
          <span className={styles.docTitle}>{t.count('checks_run', new Set(item.events.map((e) => e.subject)).size)}</span>
        ) : (
          <span className={styles.docTitle}>{newest.subject}</span>
        )}
        {doc?.state && doc.kind !== 'document' && (
          <Badge variant="secondary" className={styles.state}>
            {doc.state}
          </Badge>
        )}
        {item.failed > 0 && (
          <Badge variant="danger" className={styles.state}>
            {t.count('failed_count', item.failed)}
          </Badge>
        )}
      </div>
      <div className={styles.meta}>
        {repo && (
          <span className={styles.repo} title={doc?.repo ?? undefined}>
            {repo}
          </span>
        )}
        <Badge
          variant="outline"
          className={styles.runToggle}
          role="button"
          tabIndex={0}
          aria-expanded={open}
          title={open ? t('run_fold') : t('run_open')}
          onClick={() => toggle(item.id)}
          onKeyDown={(k: React.KeyboardEvent) => {
            if (k.key === 'Enter' || k.key === ' ') {
              k.preventDefault();
              toggle(item.id);
            }
          }}
          data-activity-run-toggle
        >
          {checks ? t.count('checks', n) : t.count('comments', n)} {open ? '▴' : '▾'}
        </Badge>
        {said && (
          <span className={styles.said} title={said}>
            “{said}”
          </span>
        )}
      </div>
    </div>
  );
};

/** One name, cut short with the whole of it on hover; a bot says so. */
const Person: React.FC<{ name: string; bot: boolean; t: ScreenText }> = ({ name, bot, t }) => (
  <span className={styles.person} data-activity-bot={bot || undefined}>
    <span className={styles.personName} title={name}>
      {name}
    </span>
    {bot && (
      <Badge variant="secondary" className={styles.botTag}>
        {t('bot')}
      </Badge>
    )}
  </span>
);

const PeopleCell: React.FC<{ item: ActivityThread }> = ({ item }) => {
  const { t } = useActivityCells();
  const shown = item.people.slice(0, PEOPLE_SHOWN);
  const rest = item.people.slice(PEOPLE_SHOWN);
  return (
    <span className={styles.people}>
      {shown.map((p) => (
        <Person key={p} name={p} bot={item.bots.includes(p)} t={t} />
      ))}
      {rest.length > 0 && (
        <span className={styles.sub} title={rest.join(', ')}>
          {t('people_more', { count: rest.length })}
        </span>
      )}
    </span>
  );
};

const WhenCell: React.FC<{ item: ActivityThread }> = ({ item }) => {
  const { language } = useActivityCells();
  const at = Date.parse(item.latest ?? '');
  if (Number.isNaN(at)) return <span className={styles.sub}>—</span>;
  return (
    <span className={styles.when} title={new Date(at).toLocaleString(language)}>
      <span>{dayLabel(item.latest, language)}</span>
      <span className={styles.sub}>{clock(item.latest as string, language)}</span>
    </span>
  );
};

const ActivityEmpty: React.FC = () => {
  const { t } = useActivityCells();
  return (
    <div data-activity-empty>
      <GridEmpty
        title={t('empty_title')}
        note={t('empty_body')}
        noMatches={t('no_matches')}
        noMatchesActions={<GridClearFilters label={t('clear_search')} />}
      />
    </div>
  );
};

/**
 * Chooses the kind a visit opens on — Comments when there are any — unless the
 * address already names one (`GridAddress` seeds that). Everything needs no
 * choice: it is what no filter shows.
 */
const DefaultKind: React.FC<{ kind: KindChoice }> = ({ kind }) => {
  const grid = useDataGrid();
  useEffect(() => {
    if (kind === 'all' || readListState(window.location.search, ADDRESS_PREFIX).filters[KIND_FILTER]) return;
    grid.getPlugin<DataGridFiltersPluginApi>('filters')?.setState(KIND_FILTER, { value: [kind] });
    // Once, on mount: later choices are the person's.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return null;
};

interface Feed {
  events: ActivityEvent[];
  documents: Map<string, ActivityDocument>;
  /** Where the next, older page starts; null when the feed is all here. */
  next: string | null;
  /** Every event of the feed, as its first page counted them. */
  total: number;
}

const NO_FEED: Feed = { events: [], documents: new Map(), next: null, total: 0 };

/** The most pages a visit reads on its own to cover the summary's week: a busier week is summed over what they hold. */
const WEEK_PAGES = 20;

/** `feed` with the page after it: the page's events after its own, the documents of both. */
function withPage(feed: Feed | null, page: ActivityFeed): Feed {
  const documents = new Map(feed?.documents ?? []);
  for (const d of page.included?.documents ?? []) documents.set(d.id, d);
  const events = [...(feed?.events ?? []), ...(page.items ?? [])];
  return {
    events,
    documents,
    next: page.next_cursor ?? null,
    // The first page counts the feed; a gear that does not page counts what it sent.
    total: feed?.total || Math.max(page.total ?? 0, events.length),
  };
}

/** Whether the events held, newest first, end inside the summary's window: the next page may still be in it. */
function endsInWindow(events: readonly ActivityEvent[], now = Date.now(), days = SUMMARY_DAYS): boolean {
  const last = events[events.length - 1];
  return !!last && recordedAt(last) >= now - days * 86_400_000;
}

const ActivityGrid: React.FC<{ feed: Feed; t: ScreenText; language: string }> = ({ feed, t, language }) => {
  const [opened, setOpened] = useState<string | null>(null);
  const [shown, setShown] = useState<ActivityThread[]>([]);
  const current = useRef(feed);
  useLayoutEffect(() => {
    current.current = feed;
  });
  // The folding depends on the kind and the bots, not on the search or the
  // page: kept per choice, so paging tens of thousands of events folds them once.
  const folded = useRef(new Map<string, { feed: Feed; rows: ActivityThread[] }>());
  const load = useCallback(async (context: DataGridLoadContext) => {
    writeGridAddress(context, ADDRESS_PREFIX, ADDRESS_FILTERS);
    const kind = kindOf(context.filters);
    const bots = botsShown(context.filters);
    const key = `${kind}|${bots}`;
    let cached = folded.current.get(key);
    if (!cached || cached.feed !== current.current) {
      const { events, documents } = current.current;
      cached = { feed: current.current, rows: threadsOf(keptEvents(events, kind, bots), documents) };
      folded.current.set(key, cached);
    }
    const kept = shownRows(cached.rows, context, LOCAL_OPTIONS);
    context.signal?.throwIfAborted();
    setShown(kept);
    return pageOfRows(kept, context);
  }, []);
  const reloadBridge = useLocalGridReload(feed);

  const columns = useMemo<DataGridTableColumn<ActivityThread>[]>(
    () => [
      { id: 'what', label: t('col_what'), component: WhatCell },
      { id: 'people', label: t('col_people'), component: PeopleCell, width: 240 },
      { id: 'when', label: t('col_when'), component: WhenCell, width: 128 },
    ],
    [t]
  );
  const { events } = feed;
  const comments = countOf(events, 'comment');
  const checks = countOf(events, 'check');
  const botComments = useMemo(() => events.filter((e) => e.by_bot).length, [events]);
  const filters = useMemo(
    () => [
      filterTagGroup({
        id: KIND_FILTER,
        label: t('which_events'),
        mode: 'radio',
        options: KIND_CHOICES.map((k) => ({
          value: k,
          label:
            k === 'all'
              ? t('kind_all')
              : t('kind_with_count', { label: t(`kind_${k}`), count: k === 'comment' ? comments : checks }),
        })),
      }),
      filterToggle({ id: BOTS_FILTER, label: t('show_bots', { count: botComments }) }),
    ],
    [t, comments, checks, botComments]
  );
  const cells = useMemo<ActivityCells>(
    () => ({ t, language, opened, toggle: (id) => setOpened((was) => (was === id ? null : id)) }),
    [t, language, opened]
  );
  // A row opens in place under itself, while it is on the page the grid shows.
  const row = opened ? shown.find((r) => r.id === opened) : undefined;
  const close = useCallback(() => setOpened(null), []);
  const detail = useMemo(
    () => ({
      openId: row?.id ?? null,
      onClose: close,
      label: (r: ActivityThread) => r.document?.title ?? r.events[0]?.subject ?? r.id,
      render: (r: ActivityThread) => <ThreadEvents row={r} t={t} language={language} />,
    }),
    [row, close, t, language]
  );

  return (
    <ActivityCellsProvider value={cells}>
      <ListGrid<ActivityThread>
        name="activity"
        label={t('activity_title')}
        columns={columns}
        load={load}
        search={t('search')}
        filters={filters}
        empty={ActivityEmpty}
        unsortable={['what', 'people']}
        minWidth="40rem"
        detail={detail}
      >
        <GridAddress prefix={ADDRESS_PREFIX} filterKeys={ADDRESS_FILTERS} />
        <DefaultKind kind={shownKind(undefined, events)} />
        {reloadBridge}
      </ListGrid>
    </ActivityCellsProvider>
  );
};

ActivityGrid.displayName = 'ActivityGrid';

/** A row's events, open under it: who, when, and what they said or found. */
const ThreadEvents: React.FC<{ row: ActivityThread; t: ScreenText; language: string }> = ({ row, t, language }) => {
  const items = row.events;
  return (
    <ul className={styles.runList} data-activity-run>
      {items.slice(0, RUN_SHOWN).map((e) => (
        <li key={e.id} className={styles.event}>
          <When iso={e.recorded} language={language} />
          <Person name={e.by} bot={!!e.by_bot} t={t} />
          {e.kind === 'check' ? (
            <span className={styles.said}>
              <b>{e.subject}</b>
              {e.severity && (
                <Badge variant={isFailed(e) ? 'danger' : 'outline'} className={styles.state}>
                  {e.severity}
                </Badge>
              )}
            </span>
          ) : (
            <span className={styles.said} title={e.text ?? undefined}>
              {e.text ? `“${e.text}”` : t('no_text')}
            </span>
          )}
          {e.url && (
            <a className={styles.sub} href={e.url} target="_blank" rel="noreferrer noopener">
              {t('open_comment')}
            </a>
          )}
        </li>
      ))}
      {items.length > RUN_SHOWN && <li className={styles.sub}>{t('run_more', { count: items.length - RUN_SHOWN })}</li>}
    </ul>
  );
};

/** The last week at a glance: what happened, on what, by whom. People only. */
const Summary: React.FC<{ summary: ActivitySummary; t: ScreenText }> = ({ summary, t }) => {
  if (summary.comments === 0 && summary.checks === 0) return null;
  return (
    <section className={styles.summary} aria-label={t('summary_title', { days: SUMMARY_DAYS })} data-activity-summary>
      <div className={styles.summaryBlock}>
        <h3 className={styles.summaryTitle}>{t('summary_title', { days: SUMMARY_DAYS })}</h3>
        <p className={styles.summaryFigure}>
          {t.count('comments', summary.comments)} · {t.count('checks', summary.checks)}
        </p>
        {summary.failed > 0 && <p className={styles.error}>{t.count('failed_count', summary.failed)}</p>}
      </div>
      {summary.documents.length > 0 && (
        <div className={styles.summaryBlock}>
          <h3 className={styles.summaryTitle}>{t('summary_documents')}</h3>
          <ol className={styles.summaryList}>
            {summary.documents.map(({ item, count }) => (
              <li key={item.id}>
                <DocumentName doc={item} fallback={numberOf(item) || item.id} />
                <span className={styles.sub}>{count}</span>
              </li>
            ))}
          </ol>
        </div>
      )}
      {summary.people.length > 0 && (
        <div className={styles.summaryBlock}>
          <h3 className={styles.summaryTitle}>{t('summary_people')}</h3>
          <ol className={styles.summaryList}>
            {summary.people.map(({ item, count }) => (
              <li key={item}>
                <span className={styles.personName} title={item}>
                  {item}
                </span>
                <span className={styles.sub}>{count}</span>
              </li>
            ))}
          </ol>
        </div>
      )}
    </section>
  );
};

export const ActivityScreen: React.FC<{ projectId: string; t: ScreenText; language: string }> = ({
  projectId,
  t,
  language,
}) => {
  const [feed, setFeed] = useState<Feed | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [older, setOlder] = useState<{ loading: boolean; error: string | null }>({ loading: false, error: null });
  // The read an older page belongs to: one that comes back after the
  // project changed, or after Try again, is dropped.
  const visit = useRef(0);

  // Bumped by Try again: the same read, once more.
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let alive = true;
    visit.current += 1;
    const api = apiRegistry.getService(ActivityApiService);
    (async () => {
      // The first page, and the pages after it while they are still inside
      // the summary's week: the summary and the chips say the whole week.
      let read: Feed | null = null;
      for (let pages = 0; pages < WEEK_PAGES; pages++) {
        const answer = await api.activity({ projectId, cursor: read?.next }).fetch();
        if (!alive) return;
        read = withPage(read, answer);
        if (!read.next || !endsInWindow(read.events)) break;
      }
      setError(null);
      setOlder({ loading: false, error: null });
      setFeed(read ?? NO_FEED);
    })().catch((e: unknown) => {
      if (!alive) return;
      setError(errText(e));
      setFeed(NO_FEED);
    });
    return () => {
      alive = false;
    };
  }, [projectId, attempt]);

  const showOlder = useCallback(() => {
    const cursor = feed?.next;
    if (!cursor) return;
    const at = visit.current;
    setOlder({ loading: true, error: null });
    apiRegistry
      .getService(ActivityApiService)
      .activity({ projectId, cursor })
      .fetch()
      .then((answer) => {
        if (visit.current !== at) return;
        setFeed((held) => withPage(held, answer));
        setOlder({ loading: false, error: null });
      })
      .catch((e: unknown) => {
        if (visit.current !== at) return;
        setOlder({ loading: false, error: errText(e) });
      });
  }, [feed, projectId]);

  const summary = useMemo(() => (feed ? summaryOf(feed.events, feed.documents) : null), [feed]);

  return (
    <ProjectPage
      title={t('activity_title')}
      help={t('activity_about')}
      helpLabel={t('help_label')}
      chips={
        feed &&
        !error && (
          <>
            <Badge variant="secondary" data-activity-count="comment">
              {t.count('comments', countOf(feed.events, 'comment'))}
            </Badge>
            <Badge variant="secondary" data-activity-count="check">
              {t.count('checks', countOf(feed.events, 'check'))}
            </Badge>
          </>
        )
      }
    >
      {error ? (
        <GridFailed message={t('activity_failed', { error })} retry={t('retry')} onRetry={() => setAttempt((n) => n + 1)} />
      ) : feed === null ? (
        <PageLoading label={t('loading')} />
      ) : (
        <>
          {summary && <Summary summary={summary} t={t} />}
          <ActivityGrid feed={feed} t={t} language={language} />
          {(feed.next || feed.events.length < feed.total) && (
            <div className={styles.older} data-activity-older>
              <span className={styles.sub}>{t('shown_of', { shown: feed.events.length, total: feed.total })}</span>
              {feed.next && (
                <Button variant="outline" size="sm" onClick={showOlder} disabled={older.loading}>
                  {older.loading ? t('loading') : t('show_older')}
                </Button>
              )}
              {older.error && (
                <span className={styles.error} role="alert">
                  {t('activity_failed', { error: older.error })}
                </span>
              )}
            </div>
          )}
        </>
      )}
    </ProjectPage>
  );
};

ActivityScreen.displayName = 'ActivityScreen';
