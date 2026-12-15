import React from 'react';
import { Button } from '@gears-frontx/ui-kit';
import { refusalFrom, refusalReason, type GitSpaceStatusDto } from '@constructor-studio/mfe-shared';
import { useConnectionListText } from '../../../i18n';
import { gitSpaceView, mayAsk } from '../../../model/gitSpace';
import styles from '../ConnectionListScreen.module.css';

interface GitSpacePanelProps {
  status: GitSpaceStatusDto | null;
  asking: boolean;
  askError: unknown;
  onAsk: () => void;
}

/**
 * The organization's Git space in the installation Git (ADR-0086): ask the
 * platform for one, then see where the request stands. Nothing at all where
 * the platform has no installation Git or the organization is connected to it
 * already.
 */
export const GitSpacePanel: React.FC<GitSpacePanelProps> = ({ status, asking, askError, onAsk }) => {
  const t = useConnectionListText();
  const view = gitSpaceView(status);
  if (view === 'hidden') return null;
  const request = status?.request ?? null;

  const refusal = askError
    ? refusalReason(askError) === 'ORGANIZATION_OWNER_REQUIRED'
      ? t('git_space_owner_only')
      : (() => {
          const r = refusalFrom(askError, 'git_space_ask_failed');
          return r.kind === 'provider' ? r.text : t(r.key);
        })()
    : null;

  return (
    <section className={styles.gitSpace} aria-label={t('git_space_title')} data-git-space={view}>
      <div className={styles.gitSpaceText}>
        <h3 className={styles.gitSpaceTitle}>{t('git_space_title')}</h3>
        <p className={styles.gitSpaceLine}>{t(view === 'ask' ? 'git_space_ask_line' : `git_space_${view}`)}</p>
        {view === 'rejected' && request?.reason && (
          <p className={styles.gitSpaceLine} data-git-space-reason>
            {t('git_space_reason', { reason: request.reason })}
          </p>
        )}
        {view === 'failed' && request?.last_error && (
          <p className={styles.gitSpaceLine} data-git-space-error>
            {request.last_error}
          </p>
        )}
        {view === 'ready' && request?.progress.gitea_org && (
          <p className={styles.gitSpaceLine} data-git-space-org>
            {t('git_space_ready_org', { org: request.progress.gitea_org })}
          </p>
        )}
        {refusal && (
          <p className={styles.gitSpaceError} role="alert">
            {refusal}
          </p>
        )}
      </div>
      {mayAsk(view) && (
        <Button size="sm" disabled={asking} onClick={onAsk} data-git-space-ask>
          {view === 'rejected' ? t('git_space_ask_again') : t('git_space_ask')}
        </Button>
      )}
    </section>
  );
};

GitSpacePanel.displayName = 'GitSpacePanel';
