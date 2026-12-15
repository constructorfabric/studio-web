/**
 * Admin › Organizations › Git spaces (ADR-0087): the platform's installation
 * Git, whether requests are approved automatically, and every organization's
 * request with Approve (or Retry) and Reject. A platform administrator's
 * alone; `OrganizationsSection` shows it to nobody else.
 */

import { useCallback, useEffect, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, Button, Card, CardContent, Checkbox, Input } from '@gears-frontx/ui-kit';
import type { GitSpaceRequestDto, GitSpaceSettingsDto } from '@constructor-studio/mfe-shared';
import { AdminApiService } from '../../api/AdminApiService';
import { ErrorLine, errText, useAdmin } from './common';
import styles from './Admin.module.css';

type Tone = 'info' | 'secondary' | 'success' | 'danger' | 'outline';

const TONE: Record<GitSpaceRequestDto['status'], Tone> = {
  pending: 'info',
  provisioning: 'secondary',
  ready: 'success',
  failed: 'danger',
  rejected: 'outline',
};

/** Whether a request takes Approve (or Retry) and Reject. */
export const decidable = (r: GitSpaceRequestDto) => ({
  approve: r.status === 'pending' || r.status === 'failed',
  reject: r.status === 'pending' || r.status === 'failed',
});

export function GitSpaceRequests() {
  const { t } = useAdmin();
  const api = apiRegistry.getService(AdminApiService);
  const [settings, setSettings] = useState<GitSpaceSettingsDto | null>(null);
  const [requests, setRequests] = useState<GitSpaceRequestDto[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [rejecting, setRejecting] = useState<string | null>(null);
  const [reason, setReason] = useState('');
  const [tick, setTick] = useState(0);
  const refresh = useCallback(() => setTick((n) => n + 1), []);

  useEffect(() => {
    let live = true;
    Promise.all([api.gitSpaceSettings.fetch({ staleTime: 0 }), api.gitSpaceRequests({}).fetch({ staleTime: 0 })]).then(
      ([s, list]) => {
        if (!live) return;
        setSettings(s);
        setRequests(list.items ?? []);
      },
      (e: unknown) => live && setError(errText(e))
    );
    return () => {
      live = false;
    };
  }, [api, tick]);

  const act = async (key: string, run: () => Promise<unknown>) => {
    setBusy(key);
    setError(null);
    try {
      await run();
      refresh();
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const installation = settings?.installation ?? null;
  const seeded = installation?.source === 'deployment_secret';

  return (
    <Card data-git-spaces>
      <CardContent className={styles.cardBody}>
        <h3 className={styles.subtitle}>{t('git_space_title')}</h3>
        <p className={styles.muted}>{t('git_space_about')}</p>
        {settings && (
          <div className={styles.inline} data-git-space-installation>
            {installation ? (
              <span>
                {t('git_space_installation', {
                  label: installation.label ?? installation.connection_id,
                  url: installation.base_url ?? '',
                })}{' '}
                {seeded && <Badge variant="secondary">{t('git_space_from_secret')}</Badge>}
              </span>
            ) : (
              <span className={styles.muted}>{t('git_space_no_installation')}</span>
            )}
            <label className={styles.check}>
              <Checkbox
                checked={settings.auto_approve}
                disabled={busy !== null}
                onCheckedChange={(v) =>
                  void act('settings', () => api.setGitSpaceSettings.fetch({ auto_approve: v === true }))
                }
                data-git-space-auto
              />
              {t('git_space_auto_approve')}
            </label>
          </div>
        )}
        {error && <ErrorLine>{error}</ErrorLine>}
        {requests === null ? (
          <p className={styles.muted}>{t('reading')}</p>
        ) : requests.length === 0 ? (
          <p className={styles.muted}>{t('git_space_none')}</p>
        ) : (
          <ul className={styles.rows}>
            {requests.map((r) => {
              const can = decidable(r);
              const id = r.organization_id;
              return (
                <li key={id} data-git-space-request={id}>
                  <span className={styles.grow}>
                    <span className={styles.name}>{r.organization_name}</span>{' '}
                    <Badge variant={TONE[r.status]} data-git-space-status={r.status}>
                      {t(`git_space_status_${r.status}`)}
                    </Badge>
                    {r.note && <span className={styles.muted}> · {r.note}</span>}
                    {r.status === 'rejected' && r.reason && (
                      <span className={styles.muted}> · {t('git_space_reason', { reason: r.reason })}</span>
                    )}
                    {r.status === 'failed' && r.last_error && (
                      <span className={styles.danger}> · {r.last_error}</span>
                    )}
                    {r.status === 'ready' && r.progress.gitea_org && (
                      <span className={styles.muted}> · {r.progress.gitea_org}</span>
                    )}
                  </span>
                  {rejecting === id ? (
                    <form
                      className={styles.inline}
                      onSubmit={(e) => {
                        e.preventDefault();
                        void act(id, async () => {
                          await api.decideGitSpace.fetch({ organization_id: id, decision: 'reject', reason: reason.trim() });
                          setRejecting(null);
                          setReason('');
                        });
                      }}
                    >
                      <Input
                        autoFocus
                        aria-label={t('git_space_reject_reason')}
                        placeholder={t('git_space_reject_reason')}
                        value={reason}
                        onChange={(e) => setReason(e.target.value)}
                        data-git-space-reason={id}
                      />
                      <Button type="submit" variant="destructive" size="sm" disabled={busy !== null || !reason.trim()}>
                        {t('git_space_reject')}
                      </Button>
                      <Button type="button" variant="ghost" size="sm" onClick={() => setRejecting(null)}>
                        {t('cancel')}
                      </Button>
                    </form>
                  ) : (
                    <>
                      {can.approve && (
                        <Button
                          size="sm"
                          disabled={busy !== null}
                          onClick={() => void act(id, () => api.decideGitSpace.fetch({ organization_id: id, decision: 'approve' }))}
                          data-git-space-approve={id}
                        >
                          {r.status === 'failed' ? t('git_space_retry') : t('git_space_approve')}
                        </Button>
                      )}
                      {can.reject && (
                        <Button
                          size="sm"
                          variant="ghost"
                          disabled={busy !== null}
                          onClick={() => {
                            setRejecting(id);
                            setReason('');
                          }}
                          data-git-space-reject={id}
                        >
                          {t('git_space_reject')}
                        </Button>
                      )}
                    </>
                  )}
                </li>
              );
            })}
          </ul>
        )}
      </CardContent>
    </Card>
  );
}
