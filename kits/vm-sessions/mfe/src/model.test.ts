import { describe, expect, it } from 'vitest';
import type { GuestImage, GuestImagesView, ReadinessReport, Settings } from './SettingsApi';
import {
  backendProblem,
  canUse,
  imageDate,
  imageNotice,
  cidrProblem,
  cloudSummary,
  detailLine,
  detailParts,
  formatBytes,
  minutesAgo,
  newRow,
  readinessStatus,
  requestText,
  runtimeBlock,
  shorten,
  stale,
  stateOf,
  suggestedCidr,
  syncProgress,
  updateOf,
  usable,
  withFlavor,
} from './model';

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
  it('lets a slow probe boot through: a warning shows, it does not block', () => {
    const slow: ReadinessReport = {
      ...report(true),
      ok: false,
      checks: [
        ...report(true).checks,
        { id: 'backend_path', ok: false, warning: true, detail: 'the probe VM did not finish booting within 13 min', fix: 'Run the check again later' },
      ],
    };
    expect(usable(slow)).toBe(true);
    expect(runtimeBlock(slow)).toBeNull();
    expect(readinessStatus(slow)).toEqual({ tone: 'warning', key: 'status_warnings', values: { count: 1 } });
    // Nothing for the infrastructure team in a warning.
    expect(requestText(slow, 'Please:')).not.toContain('backend_path');
    // A blocking failure beside it still blocks.
    const red: ReadinessReport = { ...slow, checks: [...slow.checks, { id: 'image', ok: false, detail: 'missing' }] };
    expect(usable(red)).toBe(false);
    expect(runtimeBlock(red)).toBe('readiness_failed');
    expect(readinessStatus(red)).toEqual({ tone: 'danger', key: 'status_issues', values: { count: 1 } });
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

describe("the steps' summaries", () => {
  const report = (checks: { id: string; ok: boolean }[]): ReadinessReport => ({
    checked_at: 0,
    ok: checks.every((c) => c.ok),
    fingerprint: 'x',
    checks: checks.map((c) => ({ ...c, detail: '' })),
  });

  it('counts the failing checks, and says when none ran', () => {
    expect(readinessStatus(null)).toEqual({ tone: 'secondary', key: 'status_not_checked' });
    expect(readinessStatus(report([{ id: 'cloud', ok: true }]))).toEqual({ tone: 'success', key: 'status_ready' });
    expect(readinessStatus(report([{ id: 'cloud', ok: true }, { id: 'image', ok: false }, { id: 'settings', ok: false }]))).toEqual({
      tone: 'danger',
      key: 'status_issues',
      values: { count: 2 },
    });
  });

  it('calls OpenStack connected with a credential and a project, KubeVirt with a namespace', () => {
    const openstack = { settings: { provider: { driver: 'openstack' } } as unknown as Settings, credential_set: true };
    expect(cloudSummary(openstack, 'studio')).toEqual({ connected: true, provider: 'OpenStack', where: 'studio' });
    expect(cloudSummary({ ...openstack, credential_set: false }, 'studio').connected).toBe(false);
    expect(cloudSummary(openstack, undefined).connected).toBe(false);
    const kubevirt = { settings: { provider: { driver: 'kubevirt', namespace: 'vms' } } as unknown as Settings, credential_set: false };
    expect(cloudSummary(kubevirt, undefined)).toEqual({ connected: true, provider: 'KubeVirt', where: 'vms' });
  });
});

describe("a check's lines", () => {
  it('shortens a digest in its middle and keeps the words around it', () => {
    const digest = `sha256:${'0123456789abcdef'.repeat(4)}`;
    expect(detailParts(`pinned ${digest} for launches`)).toEqual([
      { text: 'pinned ' },
      { ref: digest, short: shorten(digest) },
      { text: ' for launches' },
    ]);
    expect(shorten(digest)).toBe('sha256:0123456…89abcdef');
    expect(detailParts('connected · project studio')).toEqual([{ text: 'connected · project studio' }]);
  });

  it('keeps the first line, and folds the rest and a fix under Details', () => {
    expect(detailLine('one line', undefined)).toEqual({ line: 'one line', more: false });
    expect(detailLine('first\nsecond', undefined)).toEqual({ line: 'first', more: true });
    expect(detailLine('one line', 'do this')).toEqual({ line: 'one line', more: true });
  });
});

describe('the guest image sync', () => {
  it('reads bytes as people do, and a percentage once the size is known', () => {
    expect(formatBytes(512)).toBe('512 B');
    expect(formatBytes(1536 * 1024 * 1024)).toBe('1.5 GiB');
    expect(syncProgress({ state: 'running', bytes_done: 256, bytes_total: 1024, attempt: 1 })).toEqual({
      percent: 25,
      done: '256 B',
      total: '1.0 KiB',
    });
    expect(syncProgress({ state: 'running', bytes_done: 2048, attempt: 1 })).toEqual({ percent: null, done: '2.0 KiB', total: null });
  });
});

describe('the backend address and network', () => {
  it('takes one IPv4 address, and tells a network typed there from garbage', () => {
    expect(backendProblem('')).toBeNull();
    expect(backendProblem(' 10.0.0.1 ')).toBeNull();
    expect(backendProblem('10.0.30.0/23')).toBe('network');
    expect(backendProblem('10.0.0.256')).toBe('address');
    expect(backendProblem('backend.example.com')).toBe('address');
    expect(() => updateOf({ ...stateOf(cloud), backend_ip: '10.0.30.0/23' })).toThrow('backend_network');
    expect(() => updateOf({ ...stateOf(cloud), backend_ip: '10.0.0' })).toThrow(/^backend$/);
  });

  it('checks a backend_cidr as the backend does: CIDR form, at most a /16, no host bits, private', () => {
    expect(cidrProblem('')).toBeNull();
    expect(cidrProblem('10.0.30.0/23')).toBeNull();
    expect(cidrProblem('172.16.0.0/16')).toBeNull();
    expect(cidrProblem('192.168.1.7/32')).toBeNull();
    expect(cidrProblem('10.0.30.0')).toEqual({ kind: 'form' });
    expect(cidrProblem('10.0.30.0/')).toEqual({ kind: 'form' });
    expect(cidrProblem('10.0.0.0/8')).toEqual({ kind: 'prefix' });
    expect(cidrProblem('10.0.0.0/33')).toEqual({ kind: 'prefix' });
    expect(cidrProblem('10.0.31.0/23')).toEqual({ kind: 'host_bits', network: '10.0.30.0/23' });
    expect(cidrProblem('192.0.2.0/23')).toEqual({ kind: 'private' });
    expect(cidrProblem('172.31.255.0/16')).toEqual({ kind: 'host_bits', network: '172.31.0.0/16' });
    // Prefix spellings the backend reads (digits only, a u8): never refused for their spelling.
    expect(cidrProblem('10.0.30.0/023')).toBeNull();
    expect(cidrProblem('10.0.30.0/0023')).toBeNull();
    expect(cidrProblem('10.0.30.0/255')).toEqual({ kind: 'prefix' });
    expect(cidrProblem('10.0.30.0/256')).toEqual({ kind: 'form' });
    expect(cidrProblem('10.0.30.0/+23')).toEqual({ kind: 'form' });
  });

  it('sends backend_cidr only when changed in the form, "" clearing it, and refuses a wrong one', () => {
    const stored = stateOf({ ...cloud, backend_cidr: '10.0.30.0/23' });
    expect(stored.backend_cidr).toBe('10.0.30.0/23');
    // Unchanged: absent, so a value set elsewhere since (MCP) stays.
    expect('backend_cidr' in updateOf({ ...stored, workspace_gib: 30 }, { initial: stored }).settings).toBe(false);
    expect(updateOf({ ...stored, backend_cidr: '10.0.40.0/24' }, { initial: stored }).settings.backend_cidr).toBe('10.0.40.0/24');
    expect(updateOf({ ...stored, backend_cidr: '  ' }, { initial: stored }).settings.backend_cidr).toBe('');
    expect(() => updateOf({ ...stored, backend_cidr: '10.0.31.0/23' }, { initial: stored })).toThrow('backend_cidr');
    // A stored value in a spelling the backend took never blocks an unrelated save.
    const spelled = stateOf({ ...cloud, backend_cidr: '10.0.30.0/023' });
    expect('backend_cidr' in updateOf({ ...spelled, workspace_gib: 30 }, { initial: spelled }).settings).toBe(false);
    // Nothing loaded: a typed network is new.
    expect(updateOf({ ...stateOf(cloud), backend_cidr: '10.0.30.0/23' }).settings.backend_cidr).toBe('10.0.30.0/23');
  });

  it('sends backend_ip only when changed in the form, so the check\'s newer address stays', () => {
    const stored = stateOf(cloud);
    expect('backend_ip' in updateOf(stored, { initial: stored }).settings).toBe(false);
    expect(updateOf({ ...stored, backend_ip: '10.0.0.2' }, { initial: stored }).settings.backend_ip).toBe('10.0.0.2');
    expect('backend_ip' in updateOf({ ...stored, backend_ip: '' }, { initial: stored }).settings).toBe(false);
  });

  it('reads the backend_cidr a readiness check suggests, and nothing from a check without one', () => {
    const fix = 'Set backend_cidr to 10.0.30.0/23 (the /23 around it; widen it to the nodes\' network if the address moves farther) so the session group admits it';
    expect(suggestedCidr({ detail: 'reached', fix })).toBe('10.0.30.0/23');
    expect(suggestedCidr({ detail: `the address changed from 10.0.30.4: … ${fix}` })).toBe('10.0.30.0/23');
    expect(suggestedCidr({ detail: 'x', fix: 'Set backend_cidr to the network the backend\'s traffic leaves from (it holds 10.0.30.4; at most a /16)' })).toBeNull();
    expect(suggestedCidr({ detail: 'reached from 10.0.0.1' })).toBeNull();
  });
});

describe('the guest image choice', () => {
  const image = (id: string, extra: Partial<GuestImage> = {}): GuestImage => ({
    id, name: id, release: `sha-${id}`, status: 'active', firmware_hints: true, studio: true,
    this_release: false, chosen: false, last_good: false, booted: false, ...extra,
  });
  const view = (extra: Partial<GuestImagesView>): GuestImagesView => ({ image_mode: 'follow_release', release: 'sha-new', items: [], total: 0, ...extra });

  it('warns while an earlier release image boots in place of this version\'s', () => {
    const fallback = view({ effective_image: 'old', items: [image('new', { this_release: true, status: 'saving' }), image('old', { booted: true })] });
    expect(imageNotice(fallback)).toEqual({ key: 'image_fallback', tone: 'warning', values: { release: 'sha-new', previous: 'sha-old' } });
    // This version's image boots, or the administrator's own: nothing to say.
    expect(imageNotice(view({ effective_image: 'new', items: [image('new', { this_release: true, booted: true })] }))).toBeNull();
    expect(imageNotice(view({ effective_image: 'own', items: [image('own', { studio: false, release: undefined, booted: true })] }))).toBeNull();
    expect(imageNotice(view({}))?.key).toBe('image_none');
  });

  it('names the chosen image and this version\'s when it is there to take', () => {
    const chosen = image('old', { chosen: true, booted: true });
    expect(imageNotice(view({ image_mode: 'pinned', pinned_image: 'old', items: [chosen] }))).toEqual({ key: 'image_pinned', tone: 'muted', values: { image: 'sha-old' } });
    expect(imageNotice(view({ image_mode: 'pinned', pinned_image: 'old', items: [image('new', { this_release: true }), chosen] }))?.values)
      .toEqual({ image: 'sha-old', release: 'sha-new' });
  });

  it('offers Use for an active image that is not already the one pinned, and dates it without the clock', () => {
    const pinned = view({ image_mode: 'pinned' });
    expect(canUse(pinned, image('a', { chosen: true }))).toBe(false);
    expect(canUse(view({}), image('a', { chosen: true }))).toBe(true);
    expect(canUse(pinned, image('b', { status: 'queued' }))).toBe(false);
    expect(imageDate(image('a', { created_at: '2026-12-29T03:00:00Z' }))).toBe('2026-12-29');
    expect(imageDate(image('a'))).toBe('');
  });
});
