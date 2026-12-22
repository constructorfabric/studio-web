/**
 * The Git kit's cards on Project › Overview's main column (the
 * `project.overview.content` slot): the open pull requests by whom they wait
 * on, and the recent activity — a list of what happened, each row its kind's
 * icon, what and to what, who, and how long ago, with a link to the Activity
 * tab.
 */

import React, { useEffect, useState } from 'react';
import { apiRegistry, useApiQuery, useMfeBridge, useSharedProperty } from '@gears-frontx/react';
import { Button, Card, CardContent, CardHeader, CardTitle, Skeleton } from '@gears-frontx/ui-kit';
import {
  agoText,
  anchorKitThemeOnShadowHost,
  openScreen,
  type OpenPullRequest,
  STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT,
  StudioMfeLifecycle,
  useScreenLanguage,
} from '@constructor-studio/mfe-shared';
import kitTheme from '@gears-frontx/ui-kit/theme.css?inline';
import { ActivityApiService } from './api/ActivityApiService';
import type { ActivityEvent } from './api/types';
import { useActivityTranslations } from './i18n';
import { mfeApp } from './init';
import { pullQueues } from './model/pullQueues';
import styles from './overview.module.css';

/** How many of the latest events the card lists; the Activity tab has the rest. */
const RECENT_COUNT = 5;

/** A comment's speech bubble or a check's tick, drawn here: the kit bundles no icon set. */
function KindIcon({ kind }: { kind: ActivityEvent['kind'] }) {
  return (
    <span className={styles.icon} data-kind={kind} aria-hidden="true">
      <svg viewBox="0 0 16 16" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round">
        {kind === 'comment' ? (
          <path d="M2.5 3.5h11v7h-6l-3 2.5v-2.5h-2z" />
        ) : (
          <>
            <circle cx="8" cy="8" r="5.5" />
            <path d="M5.5 8.2l1.7 1.7 3.3-3.4" />
          </>
        )}
      </svg>
    </span>
  );
}

export function RecentActivity({ projectId }: { projectId: string }) {
  const bridge = useMfeBridge();
  const { t, loading } = useActivityTranslations();
  const language = useScreenLanguage();
  // The card's few rows are the feed's first page, asked that small.
  const feed = useApiQuery(
    apiRegistry.getService(ActivityApiService).activity({ projectId, limit: RECENT_COUNT }),
    { staleTime: 60_000 }
  );
  if (loading || feed.isLoading) return <Skeleton />;
  if (feed.isError || !feed.data?.items?.length) return null;

  return (
    <Card data-overview-recent>
      <CardHeader>
        <CardTitle render={<h2 />}>{t('recent_activity')}</CardTitle>
      </CardHeader>
      <CardContent className={styles.body}>
        <ul className={styles.list}>
          {feed.data.items.slice(0, RECENT_COUNT).map((item) => {
            const ago = agoText(item.recorded, undefined, language);
            return (
              <li key={item.id} className={styles.item} data-activity-item={item.id}>
                <KindIcon kind={item.kind} />
                <span className={styles.text}>
                  <span className={styles.line}>
                    <b>{item.event}</b> <span className={styles.subject}>{item.subject}</span>
                  </span>
                  <span className={styles.by}>{item.by}</span>
                </span>
                {ago && item.recorded && (
                  <time className={styles.time} dateTime={item.recorded} title={item.recorded}>
                    {t('activity_ago', { ago })}
                  </time>
                )}
              </li>
            );
          })}
        </ul>
        <Button variant="link" size="sm" className={styles.more} onClick={() => openScreen(bridge, '/projects/activity')}>
          {t('open_activity')}
        </Button>
      </CardContent>
    </Card>
  );
}

function ProjectOverviewActivity() {
  const project = useSharedProperty(STUDIO_SHARED_PROPERTY_CONTEXT_PROJECT);
  if (typeof project !== 'string' || !project) return null;
  return (
    <React.Fragment key={project}>
      <OpenPulls projectId={project} />
      <RecentActivity projectId={project} />
    </React.Fragment>
  );
}

function OpenPulls({ projectId }: { projectId: string }) {
  const { t, loading } = useActivityTranslations();
  const api = apiRegistry.getService(ActivityApiService);
  const [pulls, setPulls] = useState<{ items: OpenPullRequest[]; membersKnown: boolean } | 'failed' | null>(null);
  useEffect(() => {
    let live = true;
    const load = async () => {
      const items = new Map<string, OpenPullRequest>();
      let membersKnown = true;
      for (let offset = 0; live;) {
        const page = await api.openPulls({ projectId, offset }).fetch({ staleTime: 60_000 });
        if (!live) return;
        const before = items.size;
        for (const pull of page.items) items.set(pull.id, pull);
        membersKnown &&= page.members_known !== false;
        offset += page.items.length;
        if (offset >= page.total) break;
        if (items.size === before) throw new Error('The open pull request list changed while it was read');
      }
      if (live) setPulls({ items: [...items.values()], membersKnown });
    };
    void load().catch(() => { if (live) setPulls('failed'); });
    return () => { live = false; };
  }, [api, projectId]);
  if (loading || pulls === null) return <Skeleton />;
  if (pulls === 'failed') return <p role="status">{t('pulls_unavailable')}</p>;
  if (!pulls.items.length) return null;

  return (
    <Card>
      <CardHeader>
        <CardTitle>{t('open_pulls', { count: pulls.items.length })}</CardTitle>
      </CardHeader>
      <CardContent>
        {!pulls.membersKnown && <p>{t('pulls_members_unavailable')}</p>}
        {pullQueues(pulls.items).map((queue) => (
          <details key={queue.key}>
            <summary>{queue.name ?? t(`pull_queue_${queue.key}`)} · {queue.pulls.length}</summary>
            <ul>
              {queue.pulls.map((pull) => (
                <li key={pull.id}>
                  {pull.url ? <a href={pull.url} target="_blank" rel="noreferrer">{pull.title}</a> : pull.title}
                  {pull.reason && <> · {pull.reason}</>}
                </li>
              ))}
            </ul>
          </details>
        ))}
      </CardContent>
    </Card>
  );
}

class OverviewLifecycle extends StudioMfeLifecycle {
  constructor() {
    super(mfeApp, anchorKitThemeOnShadowHost(kitTheme));
  }

  protected renderContent(): React.ReactNode {
    return <ProjectOverviewActivity />;
  }
}

export default new OverviewLifecycle();
