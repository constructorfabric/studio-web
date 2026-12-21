/**
 * The chosen environment of a project with its own build (ADR-0054 §7), in
 * plain words (TEST feedback, 2026-12-02): where it runs, what runs there
 * now, the address people open it at -- the default chart's `host`, or a
 * repository chart's own settings as key/value rows -- the build to deploy
 * there, and its secrets folded. There is no profile to pick: the project has
 * one, and the environment is bound to it by itself as an address is saved
 * or a build deployed (`own-environment.ts`).
 */

import { useState } from 'react';
import { Badge, Button, Input } from '@gears-frontx/ui-kit';
import type { ConfigSecret, EnvironmentBinding } from '../../api/types';
import type { IdeBuild } from '@constructor-studio/project-git-shared';
import {
  bindingOf,
  cleanHost,
  hostOf,
  isHost,
  rowsOf,
  valuesOf,
  withHost,
  withValues,
  type ValueRow,
} from '../../model/own-environment';
import { productUrls } from '../../model/project-deploys';
import { versionOf, type LadderStep } from '../../model/releases';
import { EnvironmentSecrets, useDeployRequest } from './DeployActions';
import { TargetCell } from './Targets';
import type { TargetNames } from '../../model/environment-targets';
import { ErrorLine, OpenProduct, errText, relTime, useApi, useReleases } from './parts';
import styles from './ReleasesScreen.module.css';

export function OwnEnvironment({
  step,
  names,
  bindings,
  secrets,
  defaultChart,
  build,
  blocked,
  onChanged,
}: {
  step: LadderStep;
  names: TargetNames;
  bindings: EnvironmentBinding[];
  secrets: ConfigSecret[];
  /** Studio's default chart runs the image: it needs an address. */
  defaultChart: boolean;
  /** The build a deploy here takes: the chosen one when it fits, else the newest that does. */
  build: IdeBuild | null;
  blocked: string | null;
  onChanged: (message: string) => void;
}) {
  const { t, language, projectId } = useReleases();
  const api = useApi();
  const env = step.environment;
  const keys = secrets.filter((s) => s.environment_id === env.id).map((s) => s.key);
  const savedHost = hostOf(bindings, env.id);
  const [host, setHost] = useState(savedHost);
  const [rows, setRows] = useState<ValueRow[]>(() => rowsOf(bindingOf(bindings, env.id)?.values));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const deploy = useDeployRequest(onChanged);

  const save = async (items: EnvironmentBinding[], message: string) => {
    setBusy(true);
    setError(null);
    try {
      await api.saveBindings(projectId).fetch({ items });
      onChanged(message);
    } catch (e) {
      setError(errText(e));
    } finally {
      setBusy(false);
    }
  };
  const typed = cleanHost(host);
  const hostChanged = typed !== savedHost;
  const hostOk = typed === '' || isHost(typed);
  const saveHost = () =>
    void save(
      withHost(bindings, env.id, typed, build?.profile),
      typed
        ? t('own_address_saved', { host: typed, environment: env.name })
        : t('own_address_cleared', { environment: env.name }),
    );
  const saveRows = () => {
    const { values, duplicate } = valuesOf(rows);
    if (duplicate) {
      setError(t('own_values_duplicate', { key: duplicate }));
      return;
    }
    void save(withValues(bindings, env.id, values, build?.profile), t('own_values_saved', { environment: env.name }));
  };

  const runs = step.runs;
  const url = runs ? (productUrls(runs.outcome)[0] ?? null) : null;
  const version = build ? (build.chartVersion ?? build.buildId) : null;
  // Why Deploy waits: nothing to deploy yet, or the default chart without an address.
  const why =
    blocked ??
    (!build ? t('own_no_build') : defaultChart && !savedHost ? t('own_address_first') : hostChanged ? t('own_save_first') : null);

  return (
    <div className={styles.stack} data-own-environment-settings={env.name}>
      <div className={styles.muted} data-own-where>
        <span className={styles.chips}>
          <span>{t('own_where')}</span>
          <TargetCell env={env} namespace={step.namespace} names={names} />
        </span>
        {env.protected && (
          <>
            {' '}
            <Badge variant="info">{t('needs_approval')}</Badge>
          </>
        )}
      </div>
      <div data-own-now>
        {runs ? (
          <span className={styles.chips}>
            <span>{t('own_runs_now')}</span>
            <b>{versionOf(runs) ?? runs.product}</b>
            <span className={styles.muted}>{relTime(runs.requested_at, language)}</span>
            {url && <OpenProduct url={url} label={t('open_product')} />}
          </span>
        ) : (
          <span className={styles.muted}>{t('nothing_deployed_here')}</span>
        )}
      </div>

      {defaultChart ? (
        <form
          className={styles.field}
          data-own-address
          onSubmit={(e) => {
            e.preventDefault();
            if (hostChanged && hostOk) saveHost();
          }}
        >
          <span>
            <b>{t('own_address')}</b> <span className={styles.muted}>— {t('own_address_hint')}</span>
          </span>
          <div className={styles.row}>
            <Input
              value={host}
              onChange={(e) => setHost(e.target.value)}
              placeholder="shop.example.org"
              aria-label={t('own_address')}
              data-own-address-input
            />
            <Button size="sm" type="submit" disabled={busy || !hostChanged || !hostOk} data-own-address-save>
              {t('save')}
            </Button>
          </div>
          {!hostOk && <span className={styles.warn}>{t('own_address_invalid')}</span>}
        </form>
      ) : (
        <div className={styles.field} data-own-values>
          <span>
            <b>{t('own_values')}</b> <span className={styles.muted}>— {t('own_values_hint')}</span>
          </span>
          <ul className={styles.rows}>
            {rows.map((r, i) => (
              <li key={i} className={styles.row} data-own-value-row>
                <Input
                  value={r.key}
                  placeholder="host"
                  aria-label={t('own_value_key')}
                  onChange={(e) => setRows((all) => all.map((x, j) => (j === i ? { ...x, key: e.target.value } : x)))}
                />
                <Input
                  value={r.value}
                  placeholder="shop.example.org"
                  aria-label={t('own_value_value')}
                  onChange={(e) => setRows((all) => all.map((x, j) => (j === i ? { ...x, value: e.target.value } : x)))}
                />
                <Button size="sm" variant="ghost" onClick={() => setRows((all) => all.filter((_, j) => j !== i))}>
                  {t('remove')}
                </Button>
              </li>
            ))}
          </ul>
          <div className={styles.row}>
            <Button
              size="sm"
              variant="outline"
              onClick={() => setRows((all) => [...all, { key: '', value: '' }])}
              data-own-value-add
            >
              {t('own_value_add')}
            </Button>
            <Button size="sm" disabled={busy} onClick={saveRows} data-own-values-save>
              {t('save')}
            </Button>
          </div>
        </div>
      )}

      <div className={styles.row} data-own-deploy>
        <Button
          size="sm"
          disabled={!!why || deploy.busy}
          title={why ?? undefined}
          onClick={() =>
            build &&
            void deploy.askBuild(env, build.buildId, t('what_deploy_to', { version: version ?? '', environment: env.name }))
          }
          data-own-deploy-run
        >
          {deploy.busy ? t('starting') : version ? t('own_deploy', { version, environment: env.name }) : t('deploy')}
        </Button>
        {why && (
          <span className={styles.muted} data-own-deploy-why>
            {why}
          </span>
        )}
      </div>
      {deploy.error && <ErrorLine>{deploy.error}</ErrorLine>}
      {error && <ErrorLine>{error}</ErrorLine>}

      <details className={styles.section} data-own-secrets>
        <summary className={styles.summary}>{t('own_secrets', { count: keys.length })}</summary>
        <EnvironmentSecrets env={env} keys={keys} onChanged={onChanged} />
      </details>
    </div>
  );
}
