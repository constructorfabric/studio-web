/**
 * The build dialog (#1052): before a build starts, the plan the server says
 * for it (`POST …/builds/plan`) -- the sources it takes, the images it
 * produces with their Dockerfile and stage, how long it may take when the
 * project has built there before, and the build secrets and inputs it
 * needs, each set or missing. Only what is missing is asked for: a secret's
 * value goes to the environment's configuration secrets (`PUT
 * …/config-secrets/{key}`) and never comes back; an input is saved into the
 * build configuration. Then the build starts from the same dialog. A
 * refusal the dialog cannot clear is shown as the server says it, and the
 * build is not offered. The rules are in `model/build-start.ts`.
 */

import { useEffect, useState } from 'react';
import { Badge, Button, Dialog, DialogContent, DialogHeader, DialogTitle, Input, Textarea } from '@gears-frontx/ui-kit';
import type { IdeBuild } from '@constructor-studio/project-git-shared';
import type { BuildPlanView } from '../../api/types';
import {
  blockingRefusal,
  buildRequest,
  canStart,
  estimateMinutes,
  estimateMs,
  inputField,
  missingInputs,
  missingSecrets,
  secretField,
  withAnswers,
  withSecretSet,
  withoutField,
} from '../../model/build-start';
import { ErrorLine, errText, useApi, useReleases } from './parts';
import styles from './ReleasesScreen.module.css';

export function BuildDialog({
  environment,
  gitRef,
  builds,
  onClose,
  onStarted,
}: {
  /** The environment whose cluster builds it. */
  environment: { id: string; name: string };
  /** The branch, tag or commit; the repository's branch when absent. */
  gitRef?: string;
  /** The project's builds, newest first: the estimate's history. */
  builds: readonly IdeBuild[];
  onClose: () => void;
  /** The build started: what the screen says of it. */
  onStarted: (buildId: string) => void;
}) {
  const { t, projectId, container } = useReleases();
  const api = useApi();
  const [plan, setPlan] = useState<BuildPlanView | null>(null);
  const [readError, setReadError] = useState<string | null>(null);
  const [answers, setAnswers] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    api
      .buildPlan(projectId)
      .fetch(buildRequest(environment.id, gitRef))
      .then((p) => live && setPlan(p))
      .catch((e: unknown) => live && setReadError(errText(e)));
    return () => {
      live = false;
    };
  }, [api, projectId, environment.id, gitRef]);

  const answer = (field: string, value: string) => setAnswers((a) => ({ ...a, [field]: value }));

  const start = async () => {
    if (!plan) return;
    setBusy(true);
    setError(null);
    try {
      // Each missing secret into the environment's configuration secrets;
      // its value is dropped from the dialog once the server has it.
      for (const s of missingSecrets(plan)) {
        const field = secretField(s);
        await api.setConfigSecret(projectId, environment.id, s.key).fetch({ value: answers[field] ?? '' });
        // Set now: not asked again if a later step fails, and its value leaves the dialog.
        setPlan((p) => p && withSecretSet(p, s.key));
        setAnswers((a) => withoutField(a, field));
      }
      if (missingInputs(plan).length > 0) {
        const setup = await api.buildSetup({ projectId }).fetch({ staleTime: 0 });
        await api.saveBuildConfiguration(projectId).fetch(withAnswers(setup.configuration ?? {}, plan, answers));
      }
      const started = await api.startBuild(projectId).fetch(buildRequest(environment.id, gitRef));
      onStarted(started.build_id);
      onClose();
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };

  const estimate = estimateMs(builds, environment.id);
  const refusal = plan ? blockingRefusal(plan) : null;
  const secrets = plan?.build_secrets ?? [];
  const inputs = plan?.inputs ?? [];
  const images = plan?.images ?? [];
  const asked = plan ? missingSecrets(plan).length + missingInputs(plan).length : 0;

  return (
    <Dialog open onOpenChange={(o) => !o && !busy && onClose()}>
      <DialogContent container={container} size="lg" closeLabel={t('close')} className={styles.deployDialog} data-build-dialog>
        <DialogHeader>
          <DialogTitle>{t('build_dialog_title', { environment: environment.name })}</DialogTitle>
        </DialogHeader>
        <div className={`${styles.stack} ${styles.buildDialogBody}`}>
          {readError && <ErrorLine>{t('build_dialog_unavailable', { error: readError })}</ErrorLine>}
          {!plan && !readError && <p className={styles.muted}>{t('build_dialog_reading')}</p>}
          {plan && (
            <>
              <dl className={styles.facts} data-build-dialog-plan>
                <dt>{t('build_dialog_sources')}</dt>
                <dd>
                  <ul className={styles.list} data-build-dialog-sources>
                    {plan.sources.map((s) => (
                      <li key={s.id}>
                        <code>{s.repository}</code> @ <code>{s.commit ?? s.ref}</code>
                      </li>
                    ))}
                  </ul>
                </dd>
                <dt>{t('build_dialog_images')}</dt>
                <dd>
                  {images.length > 0 ? (
                    <ul className={styles.list} data-build-dialog-images>
                      {images.map((i) => (
                        <li key={`${i.app}:${i.name}`} data-build-dialog-image={i.name}>
                          <b>{i.name}</b> · <code>{i.repository ? `${i.repository}: ` : ''}{i.dockerfile}</code>
                          {i.target && ` → ${i.target}`}
                          {i.generated && ` · ${t('build_plan_generated')}`}
                        </li>
                      ))}
                    </ul>
                  ) : (
                    <ul className={styles.list} data-build-dialog-images>
                      {plan.image_repositories.map((r) => (
                        <li key={r}>
                          <code>{r}</code>
                        </li>
                      ))}
                    </ul>
                  )}
                </dd>
                {estimate !== null && (
                  <>
                    <dt>{t('build_dialog_estimate')}</dt>
                    <dd data-build-dialog-estimate>{t.count('build_dialog_minutes', estimateMinutes(estimate))}</dd>
                  </>
                )}
              </dl>
              {(secrets.length > 0 || inputs.length > 0) && (
                <div className={styles.stack} data-build-dialog-needs>
                  <b>{t('build_dialog_needs')}</b>
                  <ul className={styles.list}>
                    {secrets.map((s) => (
                      <li key={s.key} data-build-dialog-secret={s.key} data-set={s.set}>
                        <code>{s.key}</code> · {s.used_by.join(', ')}{' '}
                        <Badge variant={s.set ? 'secondary' : 'warning'}>{t(s.set ? 'build_dialog_set' : 'build_dialog_missing')}</Badge>
                      </li>
                    ))}
                    {inputs.map((i) => (
                      <li key={inputField(i)} data-build-dialog-input={i.key} data-set={i.set}>
                        <code>{i.key}</code> · {i.prompt}{' '}
                        <Badge variant={i.set ? 'secondary' : 'warning'}>{t(i.set ? 'build_dialog_set' : 'build_dialog_missing')}</Badge>
                      </li>
                    ))}
                  </ul>
                </div>
              )}
              {plan.warnings.length > 0 && (
                <ul className={styles.list} data-build-dialog-warnings>
                  {plan.warnings.map((w) => (
                    <li key={w} className={styles.muted}>
                      {w}
                    </li>
                  ))}
                </ul>
              )}
              {refusal && <ErrorLine>{t('build_dialog_refused', { code: refusal.code, message: refusal.message })}</ErrorLine>}
              {!refusal && asked > 0 && (
                <div className={styles.buildForm} data-build-dialog-ask>
                  <span>{t('build_dialog_ask', { environment: environment.name })}</span>
                  {missingSecrets(plan).map((s) => (
                    <label key={s.key} className={styles.buildField} data-build-dialog-ask-secret={s.key}>
                      <span>
                        <code>{s.key}</code> *
                      </span>
                      <Textarea
                        className={styles.mono}
                        rows={3}
                        autoComplete="off"
                        spellCheck={false}
                        value={answers[secretField(s)] ?? ''}
                        onChange={(e) => answer(secretField(s), e.target.value)}
                        aria-label={t('build_dialog_secret_value', { key: s.key })}
                      />
                      <span className={styles.muted}>{t('build_dialog_secret_about', { by: s.used_by.join(', ') })}</span>
                    </label>
                  ))}
                  {missingInputs(plan).map((i) => (
                    <label key={inputField(i)} className={styles.buildField} data-build-dialog-ask-input={i.key}>
                      <span>
                        <code>{i.key}</code> *
                      </span>
                      <Input
                        className={styles.mono}
                        value={answers[inputField(i)] ?? ''}
                        placeholder={i.kind === 'health_path' ? '/health' : ''}
                        onChange={(e) => answer(inputField(i), e.target.value)}
                        aria-label={t('build_dialog_input_value', { key: i.key })}
                      />
                      <span className={styles.muted}>{i.prompt}</span>
                    </label>
                  ))}
                </div>
              )}
            </>
          )}
          {error && <ErrorLine>{error}</ErrorLine>}
        </div>
        <div className={styles.row}>
          <Button size="sm" disabled={!plan || busy || !canStart(plan, answers)} onClick={() => void start()} data-build-dialog-start>
            {t(asked > 0 ? 'build_dialog_set_and_start' : 'build_dialog_start')}
          </Button>
          <Button size="sm" variant="outline" disabled={busy} onClick={onClose} data-build-dialog-cancel>
            {t('cancel')}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
