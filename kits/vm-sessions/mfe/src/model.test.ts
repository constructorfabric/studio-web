import { describe, expect, it } from 'vitest';
import type { ReadinessReport, Settings } from './SettingsApi';
import { minutesAgo, newRow, requestText, runtimeBlock, stale, stateOf, updateOf, withFlavor } from './model';

const cloud: Settings = {
  default_size: 'standard',
  workspace_gib: 20,
  gpu_organizations: [],
  sizes: { standard: { vcpus: 4, memory_gib: 8, gpus: 0, warm: 2, flavor: 'f2' } },
  provider: {
    driver: 'openstack', auth_url: 'https://keystone.example.com/v3', project: 'p', network: 'n',
    security_group: 'g', image: 'i', sha512: 'a'.repeat(128), boot_gib: 40,
  },
  backend_ip: '10.0.0.1',
  runtime: 'both',
};

const report = (ok: boolean, checkedAt = 1_000): ReadinessReport => ({
  checked_at: checkedAt,
  ok,
  fingerprint: 'x',
  checks: [
    { id: 'cloud', ok: true, detail: 'connected · project studio' },
    { id: 'image', ok, detail: ok ? 'synced' : 'missing', ...(ok ? {} : { fix: 'Allow image upload' }) },
  ],
});

describe('the settings the screen saves', () => {
  it('leaves out what Studio derives and keeps what a size row does not edit', () => {
    const update = updateOf(stateOf(cloud));
    expect(update.settings.provider).toEqual({
      driver: 'openstack', auth_url: 'https://keystone.example.com/v3', boot_gib: 40, network: 'n',
    });
    expect(update.settings.sizes.standard).toEqual({ vcpus: 4, memory_gib: 8, gpus: 0, warm: 2, flavor: 'f2' });
    expect(update.settings.backend_ip).toBe('10.0.0.1');
    expect(update.settings.runtime).toBe('both');
    expect(update.settings.readiness).toBeUndefined();
    expect(update.application_credential_secret).toBeUndefined();
    expect(update.confirm_vms_only).toBeUndefined();
  });

  it('sends a credential only when one is typed, and the confirmation only for VMs only', () => {
    const state = { ...stateOf(cloud), runtime: 'vms' as const };
    expect(updateOf(state, { credential: { id: '', secret: '' } }).application_credential_id).toBeUndefined();
    const typed = updateOf(state, { credential: { id: ' id ', secret: 's' }, confirmVmsOnly: true });
    expect(typed.application_credential_id).toBe('id');
    expect(typed.confirm_vms_only).toBe(true);
    expect(updateOf({ ...state, runtime: 'both' }, { confirmVmsOnly: true }).confirm_vms_only).toBeUndefined();
  });

  it('refuses rows without unique names or without the default, and a non-array egress list', () => {
    const state = stateOf(cloud);
    expect(() => updateOf({ ...state, default_size: 'missing' })).toThrow('size');
    expect(() => updateOf({ ...state, rows: [...state.rows, { ...state.rows[0] }] })).toThrow('size');
    expect(() => updateOf({ ...state, rows: [] })).toThrow('size');
    expect(() => updateOf({ ...state, egress_allow: '{"cidr":"192.0.2.0/24"}' })).toThrow('egress');
    expect(updateOf({ ...state, egress_allow: '[]' }).settings.egress_allow).toEqual([]);
  });

  it('keeps KubeVirt working: its own fields, no flavor, no cloud fields', () => {
    const kubevirt: Settings = {
      ...cloud,
      provider: { driver: 'kubevirt', namespace: 'sessions', storage_class: 'fast', image: 'registry.example.com/g@sha256:abc' },
    };
    const update = updateOf(stateOf(kubevirt));
    expect(update.settings.provider).toEqual({
      driver: 'kubevirt', namespace: 'sessions', storage_class: 'fast', image: 'registry.example.com/g@sha256:abc',
    });
    expect(update.settings.sizes.standard.flavor).toBeUndefined();
  });

  it('starts a new installation as an OpenStack connection running containers', () => {
    const state = stateOf(null);
    expect(state.driver).toBe('openstack');
    expect(state.runtime).toBe('pods');
    expect(state.rows).toEqual([]);
  });
});

describe('size rows', () => {
  const flavors = [
    { id: 'f1', name: 'm1.small', vcpus: 2, memory_gib: 4, disk_gib: 20, boot_from_volume: false },
    { id: 'f2', name: 'm1.standard', vcpus: 4, memory_gib: 8, disk_gib: 0, boot_from_volume: true },
  ];
  it('take vCPUs and memory from the flavor picked', () => {
    const row = stateOf(cloud).rows[0];
    expect(withFlavor(row, flavors[0])).toMatchObject({ flavor: 'f1', vcpus: 2, memory_gib: 4, rest: { warm: 2 } });
  });
  it('are added with a free name and the first flavor', () => {
    const rows = stateOf(cloud).rows;
    expect(newRow(rows, flavors)).toMatchObject({ name: 'size-2', flavor: 'f1', vcpus: 2 });
  });
});

describe('readiness on the screen', () => {
  it('blocks Both and VMs only until a green check', () => {
    expect(runtimeBlock(null)).toBe('readiness_missing');
    expect(runtimeBlock(report(false))).toBe('readiness_failed');
    expect(runtimeBlock(report(true))).toBeNull();
  });
  it('says how long ago it was checked, and when VMs only checks again first', () => {
    expect(minutesAgo(report(true, 1_000), 1_000_000 + 125_000)).toBe(2);
    expect(stale(report(true, 1_000), (1_000 + 29 * 60) * 1000)).toBe(false);
    expect(stale(report(true, 1_000), (1_000 + 30 * 60) * 1000)).toBe(true);
    expect(stale(null, 0)).toBe(true);
  });
  it('writes a request for the infrastructure team from the failing checks', () => {
    const text = requestText(report(false), 'Please:');
    expect(text).toContain('Please:');
    expect(text).toContain('- image: missing\n  Allow image upload');
    expect(text).not.toContain('cloud');
  });

  it("leads with the network check's own request and adds the other failing checks", () => {
    const red = report(false);
    const withPaths: ReadinessReport = {
      ...red,
      request: 'Constructor Studio runs IDE sessions as virtual machines ...',
      checks: [...red.checks, { id: 'backend_path', ok: false, detail: 'unreachable', fix: 'Ask for a route' }],
    };
    const text = requestText(withPaths, 'Please:');
    expect(text.startsWith('Constructor Studio runs IDE sessions')).toBe(true);
    expect(text).toContain('- image: missing');
    expect(text).not.toContain('backend_path');
    expect(requestText({ ...withPaths, checks: withPaths.checks.filter((c) => c.id !== 'image') }, 'Please:'))
      .toBe(withPaths.request);
  });
});
