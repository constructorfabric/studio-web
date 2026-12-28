import React, { useCallback, useEffect, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { createScreenTranslations, errorMessage, refusalText, type TranslationModules } from '@constructor-studio/mfe-shared';
import { SettingsApi, type Discovery, type ReadinessReport, type SessionRuntime, type View } from './SettingsApi';
import {
  type Driver,
  type FormState,
  type SizeRow,
  minutesAgo,
  newRow,
  requestText,
  runtimeBlock,
  runtimes,
  stale,
  stateOf,
  updateOf,
  withFlavor,
} from './model';
import styles from './SettingsScreen.module.css';

const modules = import.meta.glob('./i18n/*.json') as TranslationModules;
const useText = createScreenTranslations('vm_sessions', 'main', modules, './i18n');
const api = () => apiRegistry.getService(SettingsApi);
const failure = (e: unknown): string => refusalText(e) ?? errorMessage(e);

type Busy = 'connect' | 'check' | 'save' | null;

/** How often a running check is read, and how long the screen follows it. */
const CHECK_POLL_MS = 5_000;
const CHECK_WAIT_MS = 15 * 60_000;

/** Checks with a translated name; another check (a later one) shows its id. */
const knownChecks = new Set(['cloud', 'image', 'security_group', 'backend_path', 'gateway_path', 'settings']);

/**
 * Virtual machines, set up from Studio (ADR-0096 amendment 2026-12-29): ① the
 * cloud, ② readiness, ③ sizes, ④ where sessions run; the rest under Advanced.
 */
export function SettingsScreen() {
  const { t, loading } = useText();
  const [view, setView] = useState<View>();
  const [form, setForm] = useState<FormState>(stateOf(null));
  const [discovery, setDiscovery] = useState<Discovery | null>(null);
  const [report, setReport] = useState<ReadinessReport | null>(null);
  const [credential, setCredential] = useState({ id: '', secret: '' });
  const [busy, setBusy] = useState<Busy>(null);
  const [message, setMessage] = useState('');
  const [confirming, setConfirming] = useState(false);
  const [now, setNow] = useState(() => Date.now());

  const adopt = useCallback((next: View) => {
    setView(next);
    setForm(stateOf(next.settings));
    setReport(next.settings?.readiness ?? null);
  }, []);

  useEffect(() => {
    let active = true;
    void api().read.fetch({ staleTime: 0 }).then((result) => {
      if (!active) return;
      adopt(result);
      if (result.settings?.provider.driver === 'openstack' && result.credential_set) {
        void api().discover.fetch({ staleTime: 0 }).then((found) => { if (active) setDiscovery(found); }).catch(() => undefined);
      }
    }).catch((e: unknown) => { if (active) setMessage(failure(e) || t('error')); });
    const timer = setInterval(() => setNow(Date.now()), 30_000);
    return () => { active = false; clearInterval(timer); };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  if (loading || !view) return <p role="status">{message || t('loading')}</p>;
  const cloud = form.driver === 'openstack';
  const set = <K extends keyof FormState>(key: K, value: FormState[K]) => setForm((f) => ({ ...f, [key]: value }));
  const setRow = (index: number, row: SizeRow) => set('rows', form.rows.map((r, i) => (i === index ? row : r)));
  const block = runtimeBlock(report);
  const flavors = discovery?.flavors ?? [];
  const project = discovery?.project.name || report?.checks.find((c) => c.id === 'cloud' && c.ok)?.detail;

  async function connect() {
    setBusy('connect');
    setMessage('');
    try {
      const connected = await api().connect.fetch({
        auth_url: form.auth_url.trim(),
        ...(credential.id.trim() ? { application_credential_id: credential.id.trim(), application_credential_secret: credential.secret } : {}),
      });
      setDiscovery(connected.discovery);
      adopt({ settings: connected.settings, credential_set: connected.credential_set });
      setCredential({ id: '', secret: '' });
      setMessage(t('connected_saved'));
    } catch (e) {
      setMessage(failure(e));
    } finally {
      setBusy(null);
    }
  }

  async function check(): Promise<ReadinessReport | null> {
    setBusy('check');
    setMessage('');
    try {
      // The check runs in the background (a probe VM boots, a few minutes):
      // the POST starts it or answers the one running, the GET follows it.
      let checked = await api().check.fetch(undefined);
      for (let waited = 0; checked.running && waited < CHECK_WAIT_MS; waited += CHECK_POLL_MS) {
        setMessage(t('check_running'));
        await new Promise((done) => setTimeout(done, CHECK_POLL_MS));
        checked = await api().readiness.fetch({ staleTime: 0 });
      }
      if (checked.running) {
        setMessage(t('check_still_running'));
        return null;
      }
      setMessage(checked.error ?? '');
      // The check may have filled what Studio manages: read the settings again.
      adopt(await api().read.fetch({ staleTime: 0 }));
      setReport(checked.report);
      setNow(Date.now());
      return checked.report;
    } catch (e) {
      setMessage(failure(e));
      return null;
    } finally {
      setBusy(null);
    }
  }

  async function save(confirmVmsOnly = false) {
    let update;
    try {
      update = updateOf(form, { credential, confirmVmsOnly });
    } catch (e) {
      setMessage(t((e as Error).message === 'egress' ? 'invalid_egress' : 'invalid_sizes'));
      return;
    }
    setBusy('save');
    setMessage('');
    try {
      adopt(await api().save.fetch(update));
      setCredential({ id: '', secret: '' });
      setMessage(t('saved'));
    } catch (e) {
      setMessage(failure(e));
    } finally {
      setBusy(null);
    }
  }

  /** Save; leaving for Virtual machines only asks first, after a fresh check. */
  async function submit(event: React.FormEvent) {
    event.preventDefault();
    const switching = form.runtime === 'vms' && view?.settings?.runtime !== 'vms';
    if (!switching) return save();
    let latest = report;
    if (stale(latest, Date.now())) latest = await check();
    if (!latest?.ok) {
      setMessage(t('readiness_failed'));
      return;
    }
    setConfirming(true);
  }

  async function copyRequest() {
    if (!report) return;
    try {
      await navigator.clipboard.writeText(requestText(report, t('request_intro')));
      setMessage(t('request_copied'));
    } catch {
      setMessage(t('request_copy_failed'));
    }
  }

  return (
    <form className={styles.form} onSubmit={submit}>
      <h1>{t('title')}</h1>
      <p>{t('description')}</p>
      <fieldset disabled={busy !== null} className={styles.steps}>
        <section aria-labelledby="vm-cloud">
          <h2 id="vm-cloud">{t('step_cloud')}</h2>
          <label>{t('provider')}
            <select value={form.driver} onChange={(e) => set('driver', e.target.value as Driver)}>
              <option value="openstack">OpenStack</option><option value="kubevirt">KubeVirt</option>
            </select>
          </label>
          {cloud ? <>
            <label>{t('auth')}<input name="auth_url" type="url" dir="ltr" required value={form.auth_url} onChange={(e) => set('auth_url', e.target.value)} /></label>
            <label>{t('credential')}<input name="credential" autoComplete="off" dir="ltr" value={credential.id} onChange={(e) => setCredential((c) => ({ ...c, id: e.target.value }))} /></label>
            <label>{t('secret')}<input type="password" name="secret" autoComplete="new-password" value={credential.secret} onChange={(e) => setCredential((c) => ({ ...c, secret: e.target.value }))} /></label>
            <div className={styles.row}>
              <button type="button" onClick={() => void connect()} disabled={!form.auth_url.trim() || (!view.credential_set && !(credential.id.trim() && credential.secret))}>
                {t(busy === 'connect' ? 'connecting' : 'connect')}
              </button>
              <span role="status">{project ? t('connected', { project }) : t(view.credential_set ? 'set' : 'unset')}</span>
            </div>
          </> : <>
            <label>{t('namespace')}<input name="namespace" dir="ltr" required value={form.namespace} onChange={(e) => set('namespace', e.target.value)} /></label>
            <label>{t('storage')}<input name="storage_class" dir="ltr" required value={form.storage_class} onChange={(e) => set('storage_class', e.target.value)} /></label>
            <label>{t('image')}<input name="image" dir="ltr" required value={form.image} onChange={(e) => set('image', e.target.value)} /></label>
          </>}
        </section>

        <section aria-labelledby="vm-readiness">
          <h2 id="vm-readiness">{t('step_readiness')}</h2>
          {report ? <>
            <p>{t(report.ok ? 'readiness_green' : 'readiness_red', { minutes: minutesAgo(report, now) })}</p>
            <ul className={styles.checks}>
              {report.checks.map((c) => (
                <li key={c.id} data-ok={c.ok}>
                  <strong>{c.ok ? '✓' : '✗'} {knownChecks.has(c.id) ? t(`check_${c.id}`) : c.id}</strong>
                  <span>{c.detail}</span>
                  {!c.ok && c.fix && <small>{c.fix}</small>}
                </li>
              ))}
            </ul>
          </> : <p>{t('readiness_none')}</p>}
          <div className={styles.row}>
            <button type="button" onClick={() => void check()} disabled={!view.settings}>{t(busy === 'check' ? 'checking' : 'check')}</button>
            {report && !report.ok && <button type="button" onClick={() => void copyRequest()}>{t('request_copy')}</button>}
          </div>
        </section>

        <section aria-labelledby="vm-sizes">
          <h2 id="vm-sizes">{t('step_sizes')}</h2>
          <table className={styles.sizes}>
            <thead><tr>
              <th>{t('default')}</th><th>{t('size_name')}</th>{cloud && <th>{t('flavor')}</th>}<th>{t('vcpus')}</th><th>{t('memory')}</th><th />
            </tr></thead>
            <tbody>
              {form.rows.map((row, i) => (
                <tr key={i}>
                  <td><input type="radio" name="default_size" aria-label={t('default')} checked={form.default_size === row.name} onChange={() => set('default_size', row.name)} /></td>
                  <td><input aria-label={t('size_name')} dir="ltr" required value={row.name} onChange={(e) => {
                    if (form.default_size === row.name) set('default_size', e.target.value);
                    setRow(i, { ...row, name: e.target.value });
                  }} /></td>
                  {cloud && <td>
                    {flavors.length ? (
                      <select aria-label={t('flavor')} value={row.flavor} onChange={(e) => setRow(i, withFlavor(row, flavors.find((f) => f.id === e.target.value)))}>
                        {!flavors.some((f) => f.id === row.flavor) && <option value={row.flavor}>{row.flavor || '—'}</option>}
                        {flavors.map((f) => <option key={f.id} value={f.id}>{t('flavor_option', { name: f.name, vcpus: f.vcpus, memory: f.memory_gib })}</option>)}
                      </select>
                    ) : <input aria-label={t('flavor')} dir="ltr" value={row.flavor} onChange={(e) => setRow(i, { ...row, flavor: e.target.value })} />}
                  </td>}
                  <td><input aria-label={t('vcpus')} type="number" min="1" value={row.vcpus} onChange={(e) => setRow(i, { ...row, vcpus: Number(e.target.value) })} /></td>
                  <td><input aria-label={t('memory')} type="number" min="1" value={row.memory_gib} onChange={(e) => setRow(i, { ...row, memory_gib: Number(e.target.value) })} /></td>
                  <td><button type="button" aria-label={t('size_remove')} onClick={() => set('rows', form.rows.filter((_, j) => j !== i))}>×</button></td>
                </tr>
              ))}
            </tbody>
          </table>
          <button type="button" onClick={() => set('rows', [...form.rows, newRow(form.rows, flavors)])}>{t('size_add')}</button>
        </section>

        <section aria-labelledby="vm-runtime">
          <h2 id="vm-runtime">{t('step_runtime')}</h2>
          <div role="radiogroup" aria-labelledby="vm-runtime" className={styles.runtimes}>
            {runtimes.map((runtime: SessionRuntime) => {
              const blocked = runtime !== 'pods' && block !== null && view.settings?.runtime !== runtime;
              return (
                <label key={runtime} className={styles.inline}>
                  <input type="radio" name="runtime" value={runtime} checked={form.runtime === runtime} disabled={blocked} onChange={() => set('runtime', runtime)} />
                  {t(`runtime_${runtime}`)}
                </label>
              );
            })}
          </div>
          <small>{block ? t(block) : t('runtime_help')}</small>
        </section>

        <details>
          <summary>{t('advanced')}</summary>
          <div className={styles.steps}>
            {cloud && <>
              <label>{t('network')}
                {discovery?.networks.length ? (
                  <select value={form.network} onChange={(e) => set('network', e.target.value)}>
                    <option value="">—</option>
                    {discovery.networks.map((n) => <option key={n.id} value={n.id}>{n.name || n.id}{n.subnets.length ? ` (${n.subnets.map((s) => s.cidr).join(', ')})` : ''}</option>)}
                  </select>
                ) : <input dir="ltr" value={form.network} onChange={(e) => set('network', e.target.value)} />}
              </label>
              <label>{t('volume_type')}
                {discovery?.volume_types.length ? (
                  <select value={form.volume_type} onChange={(e) => set('volume_type', e.target.value)}>
                    <option value="">{t('volume_type_default')}</option>
                    {discovery.volume_types.map((v) => <option key={v.id} value={v.name}>{v.gib_left === undefined ? v.name : t('volume_type_left', { name: v.name, gib: v.gib_left })}</option>)}
                  </select>
                ) : <input dir="ltr" value={form.volume_type} onChange={(e) => set('volume_type', e.target.value)} />}
              </label>
              <label>{t('boot')}<input type="number" min="10" max="2048" value={form.boot_gib} onChange={(e) => set('boot_gib', Number(e.target.value))} /></label>
            </>}
            {!cloud && <label>{t('egress_policy')}<input dir="ltr" value={form.egress_policy} onChange={(e) => set('egress_policy', e.target.value)} /></label>}
            <label>{t('disk')}<input type="number" min="1" value={form.workspace_gib} onChange={(e) => set('workspace_gib', Number(e.target.value))} /></label>
            <label>{t('grants')}<textarea dir="ltr" rows={3} value={form.gpu_organizations} onChange={(e) => set('gpu_organizations', e.target.value)} /></label>
            <label>{t('egress')}<textarea dir="ltr" rows={4} value={form.egress_allow} onChange={(e) => set('egress_allow', e.target.value)} /></label>
            <small>{t('egress_help')}</small>
            <label>{t('backend')}<input dir="ltr" value={form.backend_ip} placeholder={t('derived')} onChange={(e) => set('backend_ip', e.target.value)} /></label>
            <label>{t('gateway')}<input type="url" dir="ltr" value={form.gateway_url} placeholder={t('derived')} onChange={(e) => set('gateway_url', e.target.value)} /></label>
            <small>{t('gateway_help')}</small>
          </div>
        </details>

        <button type="submit">{t(busy === 'save' ? 'saving' : 'save')}</button>
        <output aria-live="polite">{message}</output>
      </fieldset>

      {confirming && report && (
        <div role="dialog" aria-modal="true" aria-labelledby="vm-confirm" className={styles.dialog}>
          <h2 id="vm-confirm">{t('confirm_title')}</h2>
          <p>{t('confirm_body')}</p>
          <p>{t('confirm_checked', { minutes: minutesAgo(report, now) })}</p>
          <div className={styles.row}>
            <button type="button" onClick={() => { setConfirming(false); void save(true); }}>{t('confirm_yes')}</button>
            <button type="button" onClick={() => setConfirming(false)}>{t('confirm_no')}</button>
          </div>
        </div>
      )}
    </form>
  );
}
