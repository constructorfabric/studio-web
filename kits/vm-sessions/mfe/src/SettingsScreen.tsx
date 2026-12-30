import React, { useCallback, useEffect, useId, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import {
  Badge,
  Button,
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
  Input,
  NativeSelect,
  NativeSelectOption,
  PageHeader,
  PageHeaderContent,
  PageHeaderDescription,
  PageHeaderTitle,
  Progress,
  ProgressLabel,
  StatusDot,
  Textarea,
  ToggleGroup,
  ToggleGroupItem,
} from '@gears-frontx/ui-kit';
import { createScreenTranslations, errorMessage, refusalText, type TranslationModules } from '@constructor-studio/mfe-shared';
import {
  SettingsApi,
  type Discovery,
  type GuestImagesView,
  type ImageChoice,
  type ImageSyncView,
  type ReadinessCheck,
  type ReadinessReport,
  type SessionRuntime,
  type View,
} from './SettingsApi';
import {
  type Driver,
  type FormState,
  type SizeRow,
  type StepStatus,
  backendProblem,
  blocks,
  canUse,
  cidrProblem,
  cloudStatus,
  cloudSummary,
  detailLine,
  detailParts,
  formatBytes,
  imageDate,
  imageLabel,
  imageNotice,
  minutesAgo,
  newRow,
  readinessStatus,
  requestText,
  runtimeBlock,
  runtimeStatus,
  runtimes,
  sizesStatus,
  stale,
  stateOf,
  suggestedCidr,
  syncProgress,
  updateOf,
  usable,
  withFlavor,
} from './model';
import styles from './SettingsScreen.module.css';

const modules = import.meta.glob('./i18n/*.json') as TranslationModules;
const useText = createScreenTranslations('vm_sessions', 'main', modules, './i18n');
const api = () => apiRegistry.getService(SettingsApi);
const failure = (e: unknown): string => refusalText(e) ?? errorMessage(e);

type Text = ReturnType<typeof useText>['t'];
type Busy = 'connect' | 'check' | 'save' | 'image' | null;

/** How often a running check is read, and how long the screen follows it. */
const CHECK_POLL_MS = 5_000;
/** The probe's own wait grows with the image it boots, up to 30 minutes, plus its cleanup. */
const CHECK_WAIT_MS = 40 * 60_000;
/** How often a running guest image sync is read. */
const SYNC_POLL_MS = 3_000;

/** Checks with a translated name; another check (a later one) shows its id. */
const knownChecks = new Set(['cloud', 'image', 'security_group', 'backend_path', 'gateway_path', 'closed_egress', 'settings']);

/**
 * Virtual machines, set up from Studio (ADR-0096 amendment 2026-12-29): four
 * steps as cards, each with where it stands — ① the cloud, ② readiness, ③
 * sizes, ④ where sessions run; the rest under Advanced, folded.
 */
/** The wall clock, read in handlers (React's purity rule refuses `Date.now()` in a component's body). */
function clock(): number {
  return Date.now();
}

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
  const [changingCloud, setChangingCloud] = useState(false);
  const [advanced, setAdvanced] = useState(false);
  /** The address fields left (or refused on Save): their problems show from then on. */
  const [touched, setTouched] = useState({ backend_ip: false, backend_cidr: false });
  const [now, setNow] = useState(() => Date.now());
  const [sync, setSync] = useState<ImageSyncView | null>(null);
  /** Bumped to read the guest image sync again (after a check, which may start one). */
  const [syncRound, setSyncRound] = useState(0);
  /** The guest images to choose from and the choice (OpenStack). */
  const [images, setImages] = useState<GuestImagesView | null>(null);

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

  // The guest image Studio syncs into Glance: read once the cloud is OpenStack
  // with a credential, and followed while it uploads.
  const followSync = view?.settings?.provider.driver === 'openstack' && !!view?.credential_set;
  useEffect(() => {
    if (!followSync) return undefined;
    let active = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const read = () => {
      api().imageSync.fetch({ staleTime: 0 }).then((next) => {
        if (!active) return;
        setSync(next);
        if (next.sync.state === 'running') timer = setTimeout(read, SYNC_POLL_MS);
      }).catch(() => {
        // The sync is a detail of the image check: without it the check still says where the image stands.
        if (active) setSync(null);
      });
    };
    read();
    return () => { active = false; if (timer) clearTimeout(timer); };
  }, [followSync, syncRound]);

  // The images to choose from: read with the sync, and again when a sync ends (a new image is there).
  const syncState = sync?.sync.state;
  useEffect(() => {
    if (!followSync) return undefined;
    let active = true;
    api().images.fetch({ staleTime: 0 }).then((next) => { if (active) setImages(next); }).catch(() => {
      // Without the list the section is not shown; the image check still says what boots.
      if (active) setImages(null);
    });
    return () => { active = false; };
  }, [followSync, syncRound, syncState]);

  if (loading || !view) return <p role="status" className={styles.screen}>{message || t('loading')}</p>;
  const cloud = form.driver === 'openstack';
  const set = <K extends keyof FormState>(key: K, value: FormState[K]) => setForm((f) => ({ ...f, [key]: value }));
  const setRow = (index: number, row: SizeRow) => set('rows', form.rows.map((r, i) => (i === index ? row : r)));
  const block = runtimeBlock(report);
  const flavors = discovery?.flavors ?? [];
  const project = discovery?.project.name || report?.checks.find((c) => c.id === 'cloud' && c.ok)?.detail;
  const summary = cloudSummary(view, project);
  const backendIssue = backendProblem(form.backend_ip);
  const cidrIssue = cidrProblem(form.backend_cidr);
  const cidrText = (issue: NonNullable<typeof cidrIssue>) =>
    issue.kind === 'host_bits' ? t('invalid_cidr_host_bits', { network: issue.network }) : t(`invalid_cidr_${issue.kind}`);
  /** A network typed as the backend address goes where it belongs. */
  const moveToCidr = () => {
    setForm((f) => ({ ...f, backend_cidr: f.backend_ip.trim(), backend_ip: '' }));
    setTouched((d) => ({ ...d, backend_cidr: true }));
    setMessage(t('backend_moved'));
  };
  const takeCidr = (cidr: string) => {
    set('backend_cidr', cidr);
    setAdvanced(true);
    setMessage(t('cidr_used', { cidr }));
  };
  const cloudFolded = summary.connected && !changingCloud && form.driver === (summary.provider === 'KubeVirt' ? 'kubevirt' : 'openstack');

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
      setChangingCloud(false);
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
        // Where the probe is (its boot volume being made, the VM booting, the poll on 3003), not a silent wait.
        setMessage(checked.phase ? t('check_phase', { phase: checked.phase, minutes: Math.floor(waited / 60_000) }) : t('check_running'));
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
      setNow(clock());
      return checked.report;
    } catch (e) {
      setMessage(failure(e));
      return null;
    } finally {
      setBusy(null);
      // The image check may have started a sync.
      setSyncRound((n) => n + 1);
    }
  }

  async function save(confirmVmsOnly = false) {
    let update;
    try {
      update = updateOf(form, { credential, confirmVmsOnly, initial: stateOf(view?.settings ?? null) });
    } catch (e) {
      const what = (e as Error).message;
      if (what.startsWith('backend')) {
        setAdvanced(true);
        setTouched({ backend_ip: true, backend_cidr: true });
        setMessage(what === 'backend_cidr' && cidrIssue ? cidrText(cidrIssue) : t(what === 'backend_network' ? 'backend_is_network' : 'invalid_backend'));
        return;
      }
      setMessage(t(what === 'egress' ? 'invalid_egress' : 'invalid_sizes'));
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
    if (stale(latest, clock())) latest = await check();
    if (!usable(latest)) {
      setMessage(t('readiness_failed'));
      return;
    }
    setConfirming(true);
  }

  async function chooseImage(choice: ImageChoice) {
    setBusy('image');
    setMessage('');
    try {
      const next = await api().chooseImage.fetch(choice);
      setImages(next);
      const chosen = next.items.find((i) => i.chosen);
      setMessage(choice.mode === 'pinned' ? t('image_chosen', { image: imageLabel(chosen, next.pinned_image) }) : t('image_following'));
    } catch (e) {
      setMessage(failure(e));
    } finally {
      setBusy(null);
    }
  }

  async function copy(text: string, done: string, failed = t('copy_failed')) {
    try {
      await navigator.clipboard.writeText(text);
      setMessage(done);
    } catch {
      setMessage(failed);
    }
  }

  return (
    <form className={styles.screen} onSubmit={submit}>
      <PageHeader>
        <PageHeaderContent>
          <PageHeaderTitle>{t('title')}</PageHeaderTitle>
          <PageHeaderDescription>{t('description')}</PageHeaderDescription>
        </PageHeaderContent>
      </PageHeader>

      <fieldset disabled={busy !== null} className={styles.fieldset}>
        <ol className={styles.steps}>
          <Step n={1} id="vm-cloud" title={t('step_cloud')} status={cloudStatus(summary)} t={t}>
            {cloudFolded ? (
              <div className={styles.summaryRow} data-cloud-summary>
                <span>
                  {summary.provider === 'KubeVirt'
                    ? t('cloud_summary_kubevirt', { provider: summary.provider, namespace: summary.where })
                    : t('cloud_summary', { provider: summary.provider, project: summary.where })}
                </span>
                <Button type="button" variant="ghost" size="sm" onClick={() => setChangingCloud(true)}>{t('change')}</Button>
              </div>
            ) : (
              <div className={styles.fields}>
                <Field label={t('provider')}>
                  {(id) => (
                    <NativeSelect id={id} value={form.driver} onChange={(e) => set('driver', e.target.value as Driver)}>
                      <NativeSelectOption value="openstack">OpenStack</NativeSelectOption>
                      <NativeSelectOption value="kubevirt">KubeVirt</NativeSelectOption>
                    </NativeSelect>
                  )}
                </Field>
                {cloud ? <>
                  <Field label={t('auth')} wide>
                    {(id) => <Input id={id} name="auth_url" type="url" dir="ltr" required value={form.auth_url} onChange={(e) => set('auth_url', e.target.value)} />}
                  </Field>
                  <Field label={t('credential')}>
                    {(id) => <Input id={id} name="credential" autoComplete="off" dir="ltr" value={credential.id} onChange={(e) => setCredential((c) => ({ ...c, id: e.target.value }))} />}
                  </Field>
                  <Field label={t('secret')}>
                    {(id) => <Input id={id} type="password" name="secret" autoComplete="new-password" value={credential.secret} onChange={(e) => setCredential((c) => ({ ...c, secret: e.target.value }))} />}
                  </Field>
                  <div className={styles.actions}>
                    <Button type="button" onClick={() => void connect()} disabled={!form.auth_url.trim() || (!view.credential_set && !(credential.id.trim() && credential.secret))}>
                      {t(busy === 'connect' ? 'connecting' : 'connect')}
                    </Button>
                    {summary.connected && (
                      <Button type="button" variant="ghost" onClick={() => setChangingCloud(false)}>{t('change_cancel')}</Button>
                    )}
                    <span role="status" className={styles.muted}>{project ? t('connected', { project }) : t(view.credential_set ? 'set' : 'unset')}</span>
                  </div>
                </> : <>
                  <Field label={t('namespace')}>
                    {(id) => <Input id={id} name="namespace" dir="ltr" required value={form.namespace} onChange={(e) => set('namespace', e.target.value)} />}
                  </Field>
                  <Field label={t('storage')}>
                    {(id) => <Input id={id} name="storage_class" dir="ltr" required value={form.storage_class} onChange={(e) => set('storage_class', e.target.value)} />}
                  </Field>
                  <Field label={t('image')} wide>
                    {(id) => <Input id={id} name="image" dir="ltr" required value={form.image} onChange={(e) => set('image', e.target.value)} />}
                  </Field>
                  {summary.connected && (
                    <div className={styles.actions}>
                      <Button type="button" variant="ghost" onClick={() => setChangingCloud(false)}>{t('change_cancel')}</Button>
                    </div>
                  )}
                </>}
              </div>
            )}
          </Step>

          <Step n={2} id="vm-readiness" title={t('step_readiness')} status={readinessStatus(report)} t={t}>
            <p className={styles.muted}>
              {report
                ? t(report.ok ? 'readiness_green' : usable(report) ? 'readiness_warning' : 'readiness_red', { minutes: minutesAgo(report, now) })
                : t('readiness_none')}
            </p>
            {sync && <ImageSync view={sync} t={t} />}
            {report && (
              <ul className={styles.checks} aria-label={t('step_readiness')}>
                {report.checks.map((c) => (
                  <CheckRow
                    key={c.id}
                    check={c}
                    t={t}
                    copy={(value) => void copy(value, t('copied'))}
                    suggestion={c.id === 'backend_path' ? suggestedCidr(c) : null}
                    current={form.backend_cidr.trim()}
                    use={takeCidr}
                  />
                ))}
              </ul>
            )}
            <div className={styles.actions}>
              <Button type="button" variant="outline" onClick={() => void check()} disabled={!view.settings}>{t(busy === 'check' ? 'checking' : 'check')}</Button>
              {report && report.checks.some(blocks) && (
                <Button type="button" variant="ghost" onClick={() => void copy(requestText(report, t('request_intro')), t('request_copied'), t('request_copy_failed'))}>
                  {t('request_copy')}
                </Button>
              )}
            </div>
          </Step>

          <Step n={3} id="vm-sizes" title={t('step_sizes')} status={sizesStatus(form.rows)} t={t}>
            <div className={styles.tableWrap}>
              <table className={styles.sizes}>
                <thead><tr>
                  <th className={styles.narrow}>{t('default')}</th>
                  <th>{t('size_name')}</th>
                  {cloud && <th>{t('flavor')}</th>}
                  <th className={styles.number}>{t('vcpus')}</th>
                  <th className={styles.number}>{t('memory')}</th>
                  <th className={styles.narrow}><span className={styles.visuallyHidden}>{t('size_remove')}</span></th>
                </tr></thead>
                <tbody>
                  {form.rows.map((row, i) => (
                    <tr key={i}>
                      <td className={styles.narrow}><input type="radio" name="default_size" aria-label={t('default')} checked={form.default_size === row.name} onChange={() => set('default_size', row.name)} /></td>
                      <td><Input aria-label={t('size_name')} dir="ltr" required value={row.name} onChange={(e) => {
                        if (form.default_size === row.name) set('default_size', e.target.value);
                        setRow(i, { ...row, name: e.target.value });
                      }} /></td>
                      {cloud && <td>
                        {flavors.length ? (
                          <NativeSelect aria-label={t('flavor')} value={row.flavor} onChange={(e) => setRow(i, withFlavor(row, flavors.find((f) => f.id === e.target.value)))}>
                            {!flavors.some((f) => f.id === row.flavor) && <NativeSelectOption value={row.flavor}>{row.flavor || '—'}</NativeSelectOption>}
                            {flavors.map((f) => <NativeSelectOption key={f.id} value={f.id}>{t('flavor_option', { name: f.name, vcpus: f.vcpus, memory: f.memory_gib })}</NativeSelectOption>)}
                          </NativeSelect>
                        ) : <Input aria-label={t('flavor')} dir="ltr" value={row.flavor} onChange={(e) => setRow(i, { ...row, flavor: e.target.value })} />}
                      </td>}
                      <td className={styles.number}>
                        <span className={styles.unitInput}>
                          <Input aria-label={t('vcpus')} type="number" min="1" value={row.vcpus} onChange={(e) => setRow(i, { ...row, vcpus: Number(e.target.value) })} />
                          <span className={styles.unit} aria-hidden="true">{t('unit_vcpu')}</span>
                        </span>
                      </td>
                      <td className={styles.number}>
                        <span className={styles.unitInput}>
                          <Input aria-label={t('memory')} type="number" min="1" value={row.memory_gib} onChange={(e) => setRow(i, { ...row, memory_gib: Number(e.target.value) })} />
                          <span className={styles.unit} aria-hidden="true">{t('unit_gib')}</span>
                        </span>
                      </td>
                      <td className={styles.narrow}>
                        <Button type="button" variant="ghost" size="sm" aria-label={t('size_remove')} title={t('size_remove')} onClick={() => set('rows', form.rows.filter((_, j) => j !== i))}>×</Button>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            <div className={styles.actions}>
              <Button type="button" variant="outline" size="sm" onClick={() => set('rows', [...form.rows, newRow(form.rows, flavors)])}>{t('size_add')}</Button>
            </div>
          </Step>

          <Step n={4} id="vm-runtime" title={t('step_runtime')} status={runtimeStatus(form.runtime)} t={t}>
            <ToggleGroup
              variant="outline"
              className={styles.segmented}
              aria-labelledby="vm-runtime"
              value={[form.runtime]}
              onValueChange={(next: string[]) => {
                const picked = next[0] as SessionRuntime | undefined;
                if (picked) set('runtime', picked);
              }}
              data-runtime={form.runtime}
            >
              {runtimes.map((runtime: SessionRuntime) => {
                const blocked = runtime !== 'pods' && block !== null && view.settings?.runtime !== runtime;
                return (
                  <ToggleGroupItem
                    key={runtime}
                    value={runtime}
                    disabled={blocked}
                    title={blocked && block ? t(block) : undefined}
                    data-runtime-option={runtime}
                  >
                    {t(`runtime_${runtime}`)}
                  </ToggleGroupItem>
                );
              })}
            </ToggleGroup>
            <p className={block ? styles.reason : styles.muted} data-runtime-reason={block ?? undefined}>
              {block ? t(block) : t('runtime_help')}
            </p>
          </Step>
        </ol>

        {cloud && images && <ImageSection view={images} t={t} choose={(choice) => void chooseImage(choice)} />}

        <Card size="sm" data-advanced={advanced ? 'open' : 'closed'}>
          <CardHeader>
            <CardTitle>
              <button type="button" className={styles.disclosure} aria-expanded={advanced} aria-controls="vm-advanced" onClick={() => setAdvanced((a) => !a)}>
                <span aria-hidden="true" className={styles.chevron} data-open={advanced || undefined}>›</span>
                {t('advanced')}
              </button>
            </CardTitle>
            <CardDescription>{t('advanced_about')}</CardDescription>
          </CardHeader>
          {advanced && (
            <CardContent id="vm-advanced" className={styles.fields}>
              {cloud && <>
                <Field label={t('network')}>
                  {(id) => discovery?.networks.length ? (
                    <NativeSelect id={id} value={form.network} onChange={(e) => set('network', e.target.value)}>
                      <NativeSelectOption value="">—</NativeSelectOption>
                      {discovery.networks.map((n) => <NativeSelectOption key={n.id} value={n.id}>{n.name || n.id}{n.subnets.length ? ` (${n.subnets.map((s) => s.cidr).join(', ')})` : ''}</NativeSelectOption>)}
                    </NativeSelect>
                  ) : <Input id={id} dir="ltr" value={form.network} onChange={(e) => set('network', e.target.value)} />}
                </Field>
                <Field label={t('volume_type')}>
                  {(id) => discovery?.volume_types.length ? (
                    <NativeSelect id={id} value={form.volume_type} onChange={(e) => set('volume_type', e.target.value)}>
                      <NativeSelectOption value="">{t('volume_type_default')}</NativeSelectOption>
                      {discovery.volume_types.map((v) => <NativeSelectOption key={v.id} value={v.name}>{v.gib_left === undefined ? v.name : t('volume_type_left', { name: v.name, gib: v.gib_left })}</NativeSelectOption>)}
                    </NativeSelect>
                  ) : <Input id={id} dir="ltr" value={form.volume_type} onChange={(e) => set('volume_type', e.target.value)} />}
                </Field>
                <Field label={t('boot')}>
                  {(id) => <Input id={id} type="number" min="10" max="2048" value={form.boot_gib} onChange={(e) => set('boot_gib', Number(e.target.value))} />}
                </Field>
              </>}
              {!cloud && (
                <Field label={t('egress_policy')}>
                  {(id) => <Input id={id} dir="ltr" value={form.egress_policy} onChange={(e) => set('egress_policy', e.target.value)} />}
                </Field>
              )}
              <Field label={t('disk')}>
                {(id) => <Input id={id} type="number" min="1" value={form.workspace_gib} onChange={(e) => set('workspace_gib', Number(e.target.value))} />}
              </Field>
              <Field label={t('grants')} wide>
                {(id) => <Textarea id={id} dir="ltr" rows={3} className={styles.mono} value={form.gpu_organizations} onChange={(e) => set('gpu_organizations', e.target.value)} />}
              </Field>
              <Field label={t('egress')} hint={t('egress_help')} wide>
                {(id) => <Textarea id={id} dir="ltr" rows={4} className={styles.mono} value={form.egress_allow} onChange={(e) => set('egress_allow', e.target.value)} />}
              </Field>
              <Field
                label={t('backend')}
                error={backendIssue === 'address' && touched.backend_ip ? t('invalid_backend') : undefined}
                notice={backendIssue === 'network' ? (
                  <span className={styles.actions} data-backend-network>
                    {t('backend_is_network')}
                    <Button type="button" variant="outline" size="sm" onClick={moveToCidr}>{t('backend_move')}</Button>
                  </span>
                ) : undefined}
              >
                {(id, describedBy) => (
                  <Input
                    id={id}
                    name="backend_ip"
                    dir="ltr"
                    inputMode="decimal"
                    value={form.backend_ip}
                    placeholder={t('derived')}
                    aria-invalid={backendIssue !== null && (touched.backend_ip || backendIssue === 'network') ? true : undefined}
                    aria-describedby={describedBy}
                    onChange={(e) => set('backend_ip', e.target.value)}
                    onBlur={() => {
                      // A network left in the address field moves on its own when its own field is free.
                      if (backendIssue === 'network' && !form.backend_cidr.trim()) moveToCidr();
                      else setTouched((d) => ({ ...d, backend_ip: true }));
                    }}
                  />
                )}
              </Field>
              <Field label={t('gateway')} hint={t('gateway_help')}>
                {(id) => <Input id={id} type="url" dir="ltr" value={form.gateway_url} placeholder={t('derived')} onChange={(e) => set('gateway_url', e.target.value)} />}
              </Field>
              <Field label={t('backend_cidr')} hint={t('backend_cidr_help')} error={cidrIssue && touched.backend_cidr ? cidrText(cidrIssue) : undefined} wide>
                {(id, describedBy) => (
                  <Input
                    id={id}
                    name="backend_cidr"
                    dir="ltr"
                    value={form.backend_cidr}
                    placeholder="10.0.30.0/23"
                    aria-invalid={cidrIssue && touched.backend_cidr ? true : undefined}
                    aria-describedby={describedBy}
                    onChange={(e) => set('backend_cidr', e.target.value)}
                    onBlur={() => setTouched((d) => ({ ...d, backend_cidr: true }))}
                  />
                )}
              </Field>
            </CardContent>
          )}
        </Card>

        <div className={styles.footer}>
          <Button type="submit">{t(busy === 'save' ? 'saving' : 'save')}</Button>
          <output aria-live="polite" className={styles.muted}>{message}</output>
        </div>
      </fieldset>

      {confirming && report && (
        <div role="dialog" aria-modal="true" aria-labelledby="vm-confirm" className={styles.dialog}>
          <h2 id="vm-confirm">{t('confirm_title')}</h2>
          <p>{t('confirm_body')}</p>
          <p>{t('confirm_checked', { minutes: minutesAgo(report, now) })}</p>
          <div className={styles.actions}>
            <Button type="button" onClick={() => { setConfirming(false); void save(true); }}>{t('confirm_yes')}</Button>
            <Button type="button" variant="outline" onClick={() => setConfirming(false)}>{t('confirm_no')}</Button>
          </div>
        </div>
      )}
    </form>
  );
}

/** One step as a card: its number, title and where it stands. */
function Step({ n, id, title, status, t, children }: {
  n: number;
  id: string;
  title: string;
  status: StepStatus;
  t: Text;
  children: React.ReactNode;
}) {
  return (
    <li className={styles.step} aria-labelledby={id}>
      <Card size="sm" data-step={id}>
        <CardHeader>
          <CardTitle render={<h2 id={id} className={styles.stepTitle} />}>
            <span className={styles.stepNumber} aria-hidden="true">{n}</span>
            {title}
          </CardTitle>
          <CardAction>
            <Badge variant={status.tone} data-step-status={status.key}>{t(status.key, status.values)}</Badge>
          </CardAction>
        </CardHeader>
        <CardContent className={styles.stepBody}>{children}</CardContent>
      </Card>
    </li>
  );
}

/**
 * A labelled control; `children` gets the control's id and the ids of what
 * describes it: a notice (a hint with an action), what is wrong, the help.
 */
function Field({ label, hint, error, notice, wide = false, children }: {
  label: string;
  hint?: string;
  error?: string;
  notice?: React.ReactNode;
  wide?: boolean;
  children: (id: string, describedBy: string | undefined) => React.ReactNode;
}) {
  const id = useId();
  const described = [notice && `${id}-notice`, error && `${id}-error`, hint && `${id}-hint`].filter(Boolean).join(' ') || undefined;
  return (
    <div className={wide ? `${styles.field} ${styles.wide}` : styles.field}>
      <label htmlFor={id} className={styles.label}>{label}</label>
      {children(id, described)}
      {notice && <div id={`${id}-notice`} role="status" className={styles.reason}>{notice}</div>}
      {error && <small id={`${id}-error`} role="alert" className={styles.invalid}>{error}</small>}
      {hint && <small id={`${id}-hint`} className={styles.muted}>{hint}</small>}
    </div>
  );
}

/** A check as one line: its mark, name and first words; the rest and the fix under Details. */
function CheckRow({ check, t, copy, suggestion = null, current = '', use }: {
  check: ReadinessCheck;
  t: Text;
  copy: (value: string) => void;
  /** A `backend_cidr` the check suggests, offered in one click unless it is already the form's. */
  suggestion?: string | null;
  current?: string;
  use?: (cidr: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const { line, more } = detailLine(check.detail, check.fix);
  const detailId = useId();
  const offer = !!suggestion && suggestion !== current && !!use;
  return (
    <li className={styles.check} data-ok={check.ok} data-warning={check.warning || undefined} data-check={check.id}>
      <StatusDot
        tone={check.ok ? 'success' : check.warning ? 'warning' : 'danger'}
        className={styles.checkDot}
        aria-label={t(check.ok ? 'check_ok' : check.warning ? 'check_warning' : 'check_failed')}
      />
      <div className={styles.checkText}>
        <strong className={styles.checkTitle}>{knownChecks.has(check.id) ? t(`check_${check.id}`) : check.id}</strong>
        <span className={styles.checkLine}><Detail text={line} t={t} copy={copy} /></span>
        {open && (
          <div id={detailId} className={styles.checkMore}>
            {line !== check.detail && <p className={styles.preLine}><Detail text={check.detail} t={t} copy={copy} /></p>}
            {check.fix && <p className={styles.fix}>{check.fix}</p>}
          </div>
        )}
      </div>
      {(offer || more) && (
        <span className={styles.actions}>
          {offer && (
            <Button type="button" variant="outline" size="sm" data-use-cidr={suggestion ?? undefined} onClick={() => { if (suggestion) use?.(suggestion); }}>
              {t('cidr_use', { cidr: suggestion })}
            </Button>
          )}
          {more && (
            <Button type="button" variant="ghost" size="sm" aria-expanded={open} aria-controls={detailId} onClick={() => setOpen((o) => !o)}>
              {t(open ? 'details_hide' : 'details_show')}
            </Button>
          )}
        </span>
      )}
    </li>
  );
}

/** A check's words, a long reference in them shortened with a button that copies it whole. */
function Detail({ text, t, copy }: { text: string; t: Text; copy: (value: string) => void }) {
  return (
    <>
      {detailParts(text).map((part, i) =>
        'ref' in part ? (
          <span key={i} className={styles.ref}>
            <code title={part.ref} dir="ltr">{part.short}</code>
            {part.short !== part.ref && (
              <button type="button" className={styles.copy} aria-label={t('copy_value', { value: part.short })} title={t('copy')} onClick={() => copy(part.ref)}>
                {t('copy')}
              </button>
            )}
          </span>
        ) : (
          <React.Fragment key={i}>{part.text}</React.Fragment>
        ),
      )}
    </>
  );
}

/** The guest image's way into Glance: a bar while it uploads, the reason when it failed. */
function ImageSync({ view, t }: { view: ImageSyncView; t: Text }) {
  const { sync } = view;
  if (sync.state === 'running') {
    const progress = syncProgress(sync);
    const said = progress.total ? t('sync_bytes', { done: progress.done, total: progress.total }) : t('sync_bytes_unknown', { done: progress.done });
    return (
      <div className={styles.sync} data-image-sync="running">
        <Progress value={progress.percent} aria-valuetext={said}>
          <ProgressLabel>{t('sync_title')}</ProgressLabel>
          <span className={styles.syncValue}>{said}{progress.percent !== null ? ` · ${progress.percent}%` : ''}</span>
        </Progress>
        {sync.phase && <small className={styles.muted}>{t('sync_phase', { phase: sync.phase, attempt: sync.attempt })}</small>}
      </div>
    );
  }
  if (sync.state === 'failed') {
    return <p className={styles.reason} data-image-sync="failed">{t('sync_failed', { error: sync.error ?? '' })}</p>;
  }
  return null;
}

/**
 * Which guest image sessions boot: this Studio version's (the default; the
 * last good one until it is synced) or one the administrator chose, from the
 * images Glance holds.
 */
function ImageSection({ view, t, choose }: { view: GuestImagesView; t: Text; choose: (choice: ImageChoice) => void }) {
  /** "Use a chosen image" picked before any image is: the table is where one is chosen. */
  const [picking, setPicking] = useState(false);
  const mode = view.image_mode === 'pinned' || picking ? 'pinned' : 'follow_release';
  const notice = imageNotice(view);
  const pick = (next: 'follow_release' | 'pinned') => {
    if (next === 'follow_release') {
      setPicking(false);
      if (view.image_mode !== 'follow_release') choose({ mode: 'follow_release' });
    } else if (view.pinned_image) {
      if (view.image_mode !== 'pinned') choose({ mode: 'pinned' });
    } else {
      setPicking(true);
    }
  };
  return (
    <Card size="sm" data-image-section={view.image_mode}>
      <CardHeader>
        <CardTitle render={<h2 id="vm-image" className={styles.stepTitle} />}>{t('image_title')}</CardTitle>
        <CardDescription>{t('image_about')}</CardDescription>
      </CardHeader>
      <CardContent className={styles.stepBody}>
        <div role="radiogroup" aria-labelledby="vm-image" className={styles.actions}>
          {(['follow_release', 'pinned'] as const).map((option) => (
            <label key={option} className={styles.actions}>
              <input type="radio" name="image_mode" value={option} checked={mode === option} onChange={() => pick(option)} data-image-mode={option} />
              {t(`image_mode_${option}`)}
            </label>
          ))}
        </div>
        {notice && (
          <p className={notice.tone === 'muted' ? styles.muted : styles.reason} data-image-notice={notice.key}>
            {t(notice.key, notice.values)}
          </p>
        )}
        {picking && view.image_mode !== 'pinned' && <p className={styles.muted} data-image-pick>{t('image_pick')}</p>}
        {view.error && <p className={styles.reason} data-image-error>{t('image_list_failed', { error: view.error })}</p>}
        <div className={styles.tableWrap}>
          <table className={styles.sizes} aria-labelledby="vm-image">
            <thead><tr>
              <th>{t('image_release')}</th>
              <th>{t('image_created')}</th>
              <th className={styles.number}>{t('image_size')}</th>
              <th>{t('image_format')}</th>
              <th>{t('image_status')}</th>
              <th><span className={styles.visuallyHidden}>{t('image_marks')}</span></th>
              <th className={styles.narrow}><span className={styles.visuallyHidden}>{t('image_use')}</span></th>
            </tr></thead>
            <tbody>
              {view.items.map((image) => (
                <tr key={image.id} data-image={image.id} data-booted={image.booted || undefined}>
                  <td>
                    <code dir="ltr" title={image.artifact ?? image.id}>{image.studio ? imageLabel(image) : image.name || image.id}</code>
                    {!image.studio && <small className={styles.muted}> {t('image_own')}</small>}
                  </td>
                  <td dir="ltr">{imageDate(image)}</td>
                  <td className={styles.number}>{image.size === undefined ? '—' : formatBytes(image.size)}</td>
                  <td dir="ltr">{image.disk_format ?? '—'}</td>
                  <td>{image.status}{!image.firmware_hints && <small className={styles.muted}> · {t('image_no_hints')}</small>}</td>
                  <td>
                    <span className={styles.actions}>
                      {image.booted && <Badge variant="success" data-mark="booted">{t('image_booted')}</Badge>}
                      {image.chosen && <Badge variant="secondary" data-mark="chosen">{t('image_chosen_mark')}</Badge>}
                      {image.this_release && <Badge variant="secondary" data-mark="this_release">{t('image_this_release')}</Badge>}
                      {image.last_good && <Badge variant="secondary" data-mark="last_good">{t('image_last_good')}</Badge>}
                    </span>
                  </td>
                  <td className={styles.narrow}>
                    {canUse(view, image) && (
                      <Button type="button" variant="outline" size="sm" data-use-image={image.id} onClick={() => choose({ mode: 'pinned', image_id: image.id })}>
                        {t('image_use')}
                      </Button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        {!view.items.length && !view.error && <p className={styles.muted}>{t('image_empty')}</p>}
      </CardContent>
    </Card>
  );
}
