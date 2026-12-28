import React, { useEffect, useState } from 'react';
import { apiRegistry } from '@gears-frontx/react';
import { createScreenTranslations, type TranslationModules } from '@constructor-studio/mfe-shared';
import { SettingsApi, type SessionRuntime, type Update, type View } from './SettingsApi';
import styles from './SettingsScreen.module.css';

const modules = import.meta.glob('./i18n/*.json') as TranslationModules;
const useText = createScreenTranslations('vm_sessions', 'main', modules, './i18n');
const cloudFields = { auth_url: 'auth', project: 'project', network: 'network', security_group: 'group', image: 'image', sha512: 'checksum' };
const clusterFields = { namespace: 'namespace', storage_class: 'storage', image: 'image' };
const initial = { standard: { vcpus: 4, memory_gib: 8, gpus: 0, warm: 0 } };

/** OpenStack's root volume size and its optional Cinder volume type; an empty type is left out. */
function cloudDisks(driver: string, read: (key: string) => string): Record<string, string | number> {
  if (driver !== 'openstack') return {};
  const type = read('volume_type');
  return { boot_gib: Number(read('boot_gib') || 40), ...(type ? { volume_type: type } : {}) };
}

/** KubeVirt's optional namespace policy that closes the launchers' egress; an empty name is left out. */
function clusterPolicy(driver: string, read: (key: string) => string): Record<string, string> {
  if (driver !== 'kubevirt') return {};
  const policy = read('egress_policy');
  return policy ? { egress_policy: policy } : {};
}

/** The closed egress allow-list: a JSON array, or nothing to keep egress open. */
function egressOf(read: (key: string) => string): Pick<Update['settings'], 'egress_allow'> {
  const text = read('egress_allow');
  if (!text) return {};
  const list = JSON.parse(text) as unknown;
  if (!Array.isArray(list)) throw new Error('egress');
  return { egress_allow: list as NonNullable<Update['settings']['egress_allow']> };
}

const runtimes: SessionRuntime[] = ['pods', 'vms', 'both'];

/** Where sessions run; anything unknown is the default, pods. */
function runtimeOf(read: (key: string) => string): SessionRuntime {
  const value = read('runtime') as SessionRuntime;
  return runtimes.includes(value) ? value : 'pods';
}

export function updateOf(form: FormData): Update {
  const read = (key: string) => String(form.get(key) ?? '').trim();
  const driver = read('driver');
  const fields = driver === 'openstack' ? cloudFields : clusterFields;
  const sizes = JSON.parse(read('sizes')) as Record<string, unknown>;
  if (!sizes || Array.isArray(sizes) || !Object.prototype.hasOwnProperty.call(sizes, read('default_size'))) throw new Error('size');
  const update: Update = {
    settings: {
      provider: { driver, ...Object.fromEntries(Object.keys(fields).map((key) => [key, read(key)])), ...cloudDisks(driver, read), ...clusterPolicy(driver, read) },
      sizes,
      backend_ip: read('backend_ip'),
      default_size: read('default_size'),
      workspace_gib: Number(read('workspace_gib')),
      gpu_organizations: read('gpu_organizations').split(/\s+/).filter(Boolean),
      ...egressOf(read),
      ...(read('gateway_url') ? { gateway_url: read('gateway_url') } : {}),
      runtime: runtimeOf(read),
    },
  };
  if (driver === 'openstack' && (read('credential') || form.get('secret'))) {
    update.application_credential_id = read('credential');
    update.application_credential_secret = String(form.get('secret') ?? '');
  }
  return update;
}

export function SettingsScreen() {
  const { t, loading } = useText();
  const [view, setView] = useState<View>();
  const [driver, setDriver] = useState('kubevirt');
  const [message, setMessage] = useState('');
  const [saving, setSaving] = useState(false);
  useEffect(() => {
    let active = true;
    void apiRegistry.getService(SettingsApi).read.fetch({ staleTime: 0 }).then((result) => {
      if (!active) return;
      setDriver(String(result.settings?.provider.driver ?? 'kubevirt'));
      setView(result);
    }).catch(() => { if (active) setMessage('error'); });
    return () => { active = false; };
  }, []);
  if (loading || !view) return <p role="status">{t(message || 'loading')}</p>;
  const current = view.settings;
  const cloud = driver === 'openstack';
  async function save(event: React.FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = event.currentTarget;
    let update: Update;
    try {
      update = updateOf(new FormData(form));
    } catch {
      setMessage('invalid');
      return;
    }
    setSaving(true);
    setMessage('');
    try {
      setView(await apiRegistry.getService(SettingsApi).save.fetch(update));
      for (const key of ['secret', 'credential']) {
        const input = form.elements.namedItem(key) as HTMLInputElement | null;
        if (input) input.value = '';
      }
      setMessage('saved');
    } catch {
      setMessage('error');
    } finally {
      setSaving(false);
    }
  }
  return (
    <form className={styles.form} onSubmit={save}>
      <h1>{t('title')}</h1>
      <p>{t('description')}</p>
      <fieldset disabled={saving}>
        <label>{t('runtime')}<select name="runtime" defaultValue={current?.runtime ?? 'pods'}>
          {runtimes.map((runtime) => <option key={runtime} value={runtime}>{t(`runtime_${runtime}`)}</option>)}
        </select></label>
        <small>{t('runtime_help')}</small>
        <label>{t('provider')}<select name="driver" value={driver} onChange={(event) => setDriver(event.target.value)}>
          <option value="kubevirt">KubeVirt</option><option value="openstack">OpenStack</option>
        </select></label>
        <label>{t('backend')}<input name="backend_ip" required defaultValue={current?.backend_ip} /></label>
        <label>{t('gateway')}<input name="gateway_url" type="url" dir="ltr" defaultValue={current?.gateway_url ?? ''} /></label>
        <small>{t('gateway_help')}</small>
        {Object.entries(cloud ? cloudFields : clusterFields).map(([key, label]) => (
          <label key={driver + key}>{t(label)}
            <input name={key} required dir="ltr" defaultValue={current?.provider.driver === driver ? current.provider[key] : ''} />
          </label>
        ))}
        {cloud && <>
          <label>{t('boot')}<input type="number" min="10" max="2048" name="boot_gib" required defaultValue={current?.provider.driver === 'openstack' ? current.provider.boot_gib ?? 40 : 40} /></label>
          <label>{t('volume_type')}<input name="volume_type" dir="ltr" defaultValue={current?.provider.driver === 'openstack' ? current.provider.volume_type ?? '' : ''} /></label>
          <label>{t('credential')}<input name="credential" autoComplete="off" required={!view.credential_set} /></label>
          <label>{t('secret')}<input type="password" name="secret" autoComplete="new-password" required={!view.credential_set} /></label>
          <p>{t(view.credential_set ? 'set' : 'unset')}</p>
        </>}
        {!cloud && <label>{t('egress_policy')}<input name="egress_policy" dir="ltr" defaultValue={current?.provider.driver === 'kubevirt' ? current.provider.egress_policy ?? '' : ''} /></label>}
        <label>{t('egress')}<textarea dir="ltr" name="egress_allow" rows={4} defaultValue={current?.egress_allow ? JSON.stringify(current.egress_allow, null, 2) : ''} /></label>
        <small>{t('egress_help')}</small>
        <label>{t('disk')}<input type="number" min="1" name="workspace_gib" required defaultValue={current?.workspace_gib ?? 20} /></label>
        <label>{t('default')}<input name="default_size" required defaultValue={current?.default_size ?? 'standard'} /></label>
        <label>{t('sizes')}<textarea dir="ltr" name="sizes" rows={10} required defaultValue={JSON.stringify(current?.sizes ?? initial, null, 2)} /></label>
        <small>{t('instructions')}</small>
        <label>{t('grants')}<textarea dir="ltr" name="gpu_organizations" rows={3} defaultValue={current?.gpu_organizations.join('\n')} /></label>
        <button type="submit">{t('save')}</button>
        <output aria-live="polite">{message && t(message)}</output>
      </fieldset>
    </form>
  );
}
