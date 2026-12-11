/**
 * Project › Overview › What to do now: one card, what needs attention first
 * (the signals behind the verdict, worst first, one sentence and one action a
 * row; what the server could not read is named, never counted as nothing
 * wrong), then the project type's next steps (`NextSteps`, handed in as
 * `children`). Both groups draw their rows alike: a tone on the left edge,
 * the sentence, its button.
 */

import React from 'react';
import { Button, Card, CardContent, CardHeader, CardTitle } from '@gears-frontx/ui-kit';
import { LEVEL_TONE, type ProjectStatus } from '../../../../model/projectStatus';
import type { useOverviewSectionTranslations } from '../../../../i18n';
import styles from './OverviewSection.module.css';

type Text = ReturnType<typeof useOverviewSectionTranslations>['t'];

export function WhatToDoNow({
  status,
  t,
  reach,
  open,
  children,
}: {
  status: ProjectStatus;
  t: Text;
  /** The route an action opens here, or null: not in this portal, or its kit not installed. */
  reach: (target: string, key?: string, kit?: string | null) => string | null;
  open: (route: string | null) => void;
  /** The type's next steps, after the attention rows. */
  children?: React.ReactNode;
}) {
  return (
    <Card className={styles.todo} data-project-todo>
      <CardHeader>
        <CardTitle render={<h2 />} className={styles.cardTitle}>
          {t('todo_title')}
        </CardTitle>
      </CardHeader>
      <CardContent className={styles.todoBody}>
        <div className={styles.group} data-project-needs>
          <h3 className={styles.groupTitle}>
            {t('needs_title')}
            {status.signals.length > 0 && <span className={styles.count}>{status.signals.length}</span>}
          </h3>
          {status.signals.length === 0 ? (
            <div className={styles.muted} data-needs-empty>
              <b>{t('nothing_waits')}</b> {status.unread.length === 0 && t('nothing_waits_body')}
            </div>
          ) : (
            <ul className={styles.list}>
              {status.signals.map((s) => {
                const route = reach(s.action.target, s.key, s.kit);
                return (
                  <li
                    key={s.key}
                    className={`${styles.row} ${styles[LEVEL_TONE[s.level] ?? 'info']}`}
                    data-attention={s.key}
                    data-level={s.level}
                  >
                    <span className={styles.rowText}>
                      <b>{s.phrase}</b>
                      {s.detail && <span className={styles.muted}>{s.detail}</span>}
                    </span>
                    {route && (
                      <Button variant="outline" size="sm" onClick={() => open(route)}>
                        {s.action.label}
                      </Button>
                    )}
                  </li>
                );
              })}
            </ul>
          )}
          {status.unread.length > 0 && (
            <p className={styles.missing} data-no-answer title={t('not_read_title')}>
              {t('not_read', { sources: status.unread.join(', ') })}
            </p>
          )}
        </div>
        {children}
      </CardContent>
    </Card>
  );
}
