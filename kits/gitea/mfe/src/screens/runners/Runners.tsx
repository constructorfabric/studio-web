/**
 * The Gitea kit's section of Admin › Git spaces (the shell's
 * `admin.git-spaces.content` slot, ADR-0090 §5): the runner settings and each
 * organization's runner. An organization whose CI is Gitea Actions runs its
 * workflows on a runner Studio provisions in a namespace of its own on a
 * Kubernetes cluster; this is where a platform administrator says which
 * cluster (its address, CA and the deployer token a cluster administrator
 * handed over) and which images, and sees what each runner is doing.
 *
 * - The settings stored here win over the deployment's environment variables,
 *   which apply only while nothing is stored; the section says which one
 *   provisioning reads now. The token is write-only: the section says whether
 *   one is kept and takes a new one, never shows it.
 * - Saved, or cleared after a confirmation, the settings are read again.
 * - Each organization with a ready Git space has its runner's state read on
 *   its own, so one that fails (no cluster settings, a cluster that does not
 *   answer) says so in its row and touches no other.
 * - A platform administrator's alone: a refused read shows the refusal and
 *   nothing else.
 */

import { useCallback, useEffect, useRef, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { Badge, Button, Card, CardContent, Input, Textarea } from '@gears-frontx/ui-kit';
import {
  errorMessage,
  refusalText,
  responseStatus,
  useHostChrome,
  useKitContentChanges,
  type ScreenText,
} from '@constructor-studio/mfe-shared';
import { GiteaApiService, type RunnerSettings, type RunnerStatus } from '../../api/GiteaApiService';
import { useRunnersTranslations } from '../../i18n';
import {
  bodyOf,
  changed,
  formOf,
  problemsOf,
  runnerRows,
  runnerState,
  sourceKey,
  type RunnerRow,
  type RunnerSettingsForm,
} from '../../model/runners';
import styles from './Runners.module.css';

/** The gear's own words for a refusal, else the error's message. */
const errText = (e: unknown): string => refusalText(e) ?? errorMessage(e);

export function Runners() {
  const { containerRef, dataTheme, language } = useHostChrome();
  const { t, loading } = useRunnersTranslations();
  return (
    <div ref={containerRef} className={styles.root} data-theme={dataTheme} data-runners-root>
      {!loading && <Section t={t} language={language} />}
    </div>
  );
}

function Section({ t, language }: { t: ScreenText; language: string }) {
  const api = apiRegistry.getService(GiteaApiService);
  const [settings, setSettings] = useState<RunnerSettings | null>(null);
  /** Each read of the settings: the form starts again from what is stored, the token field empty. */
  const [version, setVersion] = useState(0);
  const [readError, setReadError] = useState<{ refused: boolean; text: string } | null>(null);
  /** Bumped after a save or a clear, and by Retry: the settings and the runners are read again. */
  const [tick, setTick] = useState(0);
  const reread = useCallback(() => setTick((n) => n + 1), []);
  /** The screen read its list again (a Git space made ready, say): the runners are read again too. */
  const changes = useKitContentChanges('admin.git-spaces.content');

  useEffect(() => {
    let live = true;
    api.runnerSettings.fetch({ staleTime: 0 }).then(
      (s) => {
        if (!live) return;
        setSettings(s);
        setVersion((v) => v + 1);
        setReadError(null);
      },
      (e: unknown) => {
        if (!live) return;
        setSettings(null);
        setReadError({ refused: responseStatus(e) === 403, text: errText(e) });
      }
    );
    return () => {
      live = false;
    };
  }, [api, tick]);

  if (readError) {
    return (
      <Card data-runners-refused={readError.refused ? 'refused' : 'failed'}>
        <CardContent className={styles.cardBody}>
          <h3 className={styles.subtitle}>{t('title')}</h3>
          <div className={styles.inline}>
            <span className={styles.error}>{readError.text}</span>
            {!readError.refused && (
              <Button size="sm" variant="outline" onClick={reread}>
                {t('retry')}
              </Button>
            )}
          </div>
        </CardContent>
      </Card>
    );
  }
  if (!settings) return <p className={styles.muted}>{t('reading')}</p>;
  return (
    <>
      <SettingsCard key={version} settings={settings} t={t} language={language} onChanged={reread} />
      <RunnerList
        t={t}
        revision={version + changes}
        configured={settings.source === 'environment' || (settings.source === 'stored' && settings.token_set)}
      />
    </>
  );
}

/** An instant, in the reader's language. */
function when(at: string, language: string): string {
  const d = new Date(at);
  return Number.isNaN(d.getTime()) ? at : d.toLocaleString(language);
}

function SettingsCard({
  settings,
  t,
  language,
  onChanged,
}: {
  settings: RunnerSettings;
  t: ScreenText;
  language: string;
  onChanged: () => void;
}) {
  const api = apiRegistry.getService(GiteaApiService);
  const [form, setForm] = useState<RunnerSettingsForm>(() => formOf(settings));
  const [busy, setBusy] = useState<'save' | 'clear' | null>(null);
  const [error, setError] = useState<string | null>(null);
  /** Save was asked for: the problems found are shown from then on. */
  const [tried, setTried] = useState(false);
  const [confirming, setConfirming] = useState(false);

  const problems = problemsOf(form, settings.token_set);
  const dirty = changed(form, settings);
  const set = (key: keyof RunnerSettingsForm) => (value: string) => setForm((f) => ({ ...f, [key]: value }));

  const save = async () => {
    setTried(true);
    if (problems.length > 0) return;
    setBusy('save');
    setError(null);
    try {
      await api.updateRunnerSettings.fetch(bodyOf(form));
      onChanged();
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const clear = async () => {
    setBusy('clear');
    setError(null);
    try {
      await api.clearRunnerSettings.fetch(undefined);
      setConfirming(false);
      onChanged();
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(null);
    }
  };

  const stored = settings.source === 'stored' || settings.token_set;

  return (
    <Card data-runner-settings>
      <CardContent className={styles.cardBody}>
        <h3 className={styles.subtitle}>{t('title')}</h3>
        <p className={styles.about}>{t('about')}</p>
        <p className={styles.about}>{t('about_cluster')}</p>
        <p className={styles.about}>{t('about_precedence')}</p>
        <div className={styles.inline} data-runner-source={settings.source}>
          <Badge variant={settings.source === 'none' ? 'outline' : 'secondary'}>{t(sourceKey(settings))}</Badge>
          {settings.source === 'stored' && settings.environment && (
            <span className={styles.sub} data-runner-environment-too>
              {t('environment_too')}
            </span>
          )}
          {settings.updated_at && (
            <span className={styles.sub}>{t('saved_at', { at: when(settings.updated_at, language) })}</span>
          )}
        </div>

        <div className={styles.fields}>
          <label className={styles.field}>
            <span className={styles.label}>{t('field_url')}</span>
            <Input
              value={form.cluster_url}
              placeholder={t('field_url_hint')}
              spellCheck={false}
              autoComplete="off"
              disabled={busy !== null}
              onChange={(e) => set('cluster_url')(e.target.value)}
              data-runner-field="cluster_url"
            />
          </label>
          <label className={styles.field}>
            <span className={styles.label}>{t('field_ca')}</span>
            <Textarea
              className={styles.ca}
              rows={6}
              value={form.cluster_ca}
              placeholder={t('field_ca_hint')}
              spellCheck={false}
              disabled={busy !== null}
              onChange={(e) => set('cluster_ca')(e.target.value)}
              data-runner-field="cluster_ca"
            />
          </label>
          <label className={styles.field}>
            <span className={styles.inline}>
              <span className={styles.label}>{t('field_token')}</span>
              <Badge
                variant={settings.token_set ? 'success' : 'outline'}
                data-runner-token={settings.token_set ? 'set' : 'not-set'}
              >
                {settings.token_set ? t('token_set') : t('token_not_set')}
              </Badge>
            </span>
            <Input
              type="password"
              value={form.cluster_token}
              placeholder={settings.token_set ? t('token_replace') : t('token_new')}
              spellCheck={false}
              autoComplete="new-password"
              disabled={busy !== null}
              onChange={(e) => set('cluster_token')(e.target.value)}
              data-runner-field="cluster_token"
            />
            <span className={styles.hint}>{t('token_hint')}</span>
          </label>
          <label className={styles.field}>
            <span className={styles.label}>{t('field_runner_image')}</span>
            <Input
              className={styles.mono}
              value={form.runner_image}
              placeholder={t('image_hint')}
              spellCheck={false}
              autoComplete="off"
              disabled={busy !== null}
              onChange={(e) => set('runner_image')(e.target.value)}
              data-runner-field="runner_image"
            />
          </label>
          <label className={styles.field}>
            <span className={styles.label}>{t('field_job_image')}</span>
            <Input
              className={styles.mono}
              value={form.job_image}
              placeholder={t('image_hint')}
              spellCheck={false}
              autoComplete="off"
              disabled={busy !== null}
              onChange={(e) => set('job_image')(e.target.value)}
              data-runner-field="job_image"
            />
          </label>
        </div>

        {tried && problems.length > 0 && (
          <ul className={`${styles.problems} ${styles.error}`} data-runner-problems>
            {problems.map((p) => (
              <li key={p} data-runner-problem={p}>
                {t(p)}
              </li>
            ))}
          </ul>
        )}
        {error && (
          <p className={styles.error} role="alert" data-runner-error>
            {error}
          </p>
        )}

        <div className={styles.actions}>
          <Button size="sm" disabled={busy !== null || !dirty} onClick={() => void save()} data-runner-save>
            {busy === 'save' ? t('saving') : t('save')}
          </Button>
          {dirty && (
            <Button size="sm" variant="ghost" disabled={busy !== null} onClick={() => setForm(formOf(settings))} data-runner-reset>
              {t('reset')}
            </Button>
          )}
          {stored && !confirming && (
            <Button size="sm" variant="outline" disabled={busy !== null} onClick={() => setConfirming(true)} data-runner-clear>
              {t('clear')}
            </Button>
          )}
        </div>
        {confirming && (
          <div className={styles.inline} role="alertdialog" aria-label={t('clear')} data-runner-clear-confirm>
            <span>{t('clear_confirm')}</span>
            <Button size="sm" variant="destructive" disabled={busy !== null} onClick={() => void clear()} data-runner-clear-yes>
              {t('clear_yes')}
            </Button>
            <Button size="sm" variant="ghost" disabled={busy !== null} onClick={() => setConfirming(false)}>
              {t('cancel')}
            </Button>
          </div>
        )}
      </CardContent>
    </Card>
  );
}

/** Each organization with a ready Git space, and its runner. */
interface RunnerListProps {
  t: ScreenText;
  revision: number;
  configured: boolean;
}

function RunnerList({ t, revision, configured }: RunnerListProps) {
  const api = apiRegistry.getService(GiteaApiService);
  const [rows, setRows] = useState<RunnerRow[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    api.readyGitSpaces.fetch({ staleTime: 0 }).then(
      (list) => {
        if (!live) return;
        setRows(runnerRows(list.items ?? []));
        setError(null);
      },
      (e: unknown) => {
        if (!live) return;
        setRows([]);
        setError(errText(e));
      }
    );
    return () => {
      live = false;
    };
  }, [api, revision]);

  return (
    <Card data-runner-states>
      <CardContent className={styles.cardBody}>
        <h3 className={styles.subtitle}>{t('state_title')}</h3>
        <p className={styles.muted}>{t('provision_hint')}</p>
        {!configured && <p className={styles.muted}>{t('settings_needed')}</p>}
        {rows === null ? (
          <p className={styles.muted}>{t('reading')}</p>
        ) : error ? (
          <p className={styles.error} data-runner-states-error>
            {error}
          </p>
        ) : rows.length === 0 ? (
          <p className={styles.muted} data-runner-states-none>
            {t('state_none')}
          </p>
        ) : (
          <ul className={styles.rows}>
            {rows.map((row) => (
              <RunnerItem key={row.organizationId} row={row} t={t} revision={revision} configured={configured} />
            ))}
          </ul>
        )}
      </CardContent>
    </Card>
  );
}

const STATE_TONE = { ready: 'success', starting: 'info', absent: 'outline' } as const;

function RunnerItem({ row, t, revision, configured }: RunnerListProps & { row: RunnerRow }) {
  const api = apiRegistry.getService(GiteaApiService);
  const [status, setStatus] = useState<RunnerStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState<'provision' | 'remove' | null>(null);
  const [retry, setRetry] = useState(0);
  // A read started before a mutation must never overwrite its returned status.
  const sequence = useRef(0);
  const writing = useRef(false);

  useEffect(() => {
    // Without runner settings there is no cluster to ask: the list says so once.
    if (writing.current || !configured) return;
    let live = true;
    const request = ++sequence.current;
    api.runner({ organizationId: row.organizationId }).fetch({ staleTime: 0 }).then(
      (s) => {
        if (!live || request !== sequence.current) return;
        setStatus(s);
        setError(null);
      },
      (e: unknown) => {
        if (!live || request !== sequence.current) return;
        setStatus(null);
        setError(errText(e));
      }
    );
    return () => {
      live = false;
    };
  }, [api, row.organizationId, revision, retry, configured]);

  async function change(action: 'provision' | 'remove') {
    if (writing.current || (action === 'provision' ? !configured : !confirming)) return;
    writing.current = true;
    sequence.current++;
    setBusy(action);
    setError(null);
    setConfirming(false);
    try {
      const endpoint = action === 'provision' ? api.provisionRunner(row.organizationId) : api.removeRunner(row.organizationId);
      setStatus(await endpoint.fetch(undefined));
    } catch (e) {
      setError(errText(e));
    } finally {
      writing.current = false;
      setBusy(null);
    }
  }

  const state = status ? runnerState(status) : null;
  return (
    <li data-runner-row={row.organizationId}>
      <span className={styles.name}>{row.name}</span>
      {row.giteaOrg && <span className={`${styles.sub} ${styles.mono}`}>{row.giteaOrg}</span>}
      {status && state && (
        <>
          <Badge variant={STATE_TONE[state]} data-runner-state={state}>
            {t(`state_${state}`)}
          </Badge>
          <span className={styles.sub}>{t('state_registered', { count: status.registered })}</span>
          <span className={`${styles.sub} ${styles.mono}`}>{t('state_namespace', { namespace: status.namespace })}</span>
        </>
      )}
      {error && (
        <span role="alert" className={styles.error} data-runner-row-error>
          {error}
        </span>
      )}
      {configured && !status && !error && !busy && <span className={styles.muted}>{t('reading')}</span>}
      <div className={styles.actions} aria-busy={busy !== null}>
        {busy ? (
          <span role="status">{t(busy === 'provision' ? 'provisioning' : 'removing')}</span>
        ) : confirming ? (
          <div role="alertdialog" aria-label={t('remove')} className={styles.inline}>
            <span>{t('remove_confirm', { name: row.name })}</span>
            <Button size="sm" variant="destructive" onClick={() => void change('remove')}>
              {t('remove_yes')}
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setConfirming(false)}>
              {t('cancel')}
            </Button>
          </div>
        ) : (
          <>
            <Button size="sm" variant="outline" disabled={!configured || (!status && !error)} onClick={() => void change('provision')}>
              {t(state && state !== 'absent' ? 'reprovision' : 'provision')}
            </Button>
            {state && state !== 'absent' && (
              <Button size="sm" variant="ghost" onClick={() => setConfirming(true)}>
                {t('remove')}
              </Button>
            )}
            {error && (
              <Button size="sm" variant="ghost" onClick={() => setRetry((n) => n + 1)}>
                {t('retry')}
              </Button>
            )}
          </>
        )}
      </div>
    </li>
  );
}
