import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { ReadinessReport, Settings, View } from './SettingsApi';

const { service } = vi.hoisted(() => ({
  service: {
    read: { fetch: vi.fn() },
    save: { fetch: vi.fn() },
    discover: { fetch: vi.fn() },
    connect: { fetch: vi.fn() },
    readiness: { fetch: vi.fn() },
    check: { fetch: vi.fn() },
  },
}));

vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  createScreenTranslations: () => () => ({
    t: (key: string, params?: Record<string, unknown>) => (params ? `${key}:${Object.values(params).join(',')}` : key),
    loading: false,
  }),
}));

import { SettingsScreen } from './SettingsScreen';

const nowSecs = () => Math.floor(Date.now() / 1000);
const report = (ok: boolean, checkedAt = nowSecs()): ReadinessReport => ({
  checked_at: checkedAt,
  ok,
  fingerprint: 'x',
  checks: [
    { id: 'cloud', ok: true, detail: 'connected · project studio' },
    { id: 'image', ok, detail: ok ? 'synced' : 'not in Glance', ...(ok ? {} : { fix: 'Allow image upload' }) },
  ],
});
const settings = (readiness?: ReadinessReport): Settings => ({
  default_size: 'standard',
  workspace_gib: 20,
  gpu_organizations: [],
  sizes: { standard: { vcpus: 4, memory_gib: 8, flavor: 'f2' } },
  provider: { driver: 'openstack', auth_url: 'https://keystone.example.com/v3', project: 'p', network: 'n' },
  runtime: 'pods',
  ...(readiness ? { readiness } : {}),
});
const discovery = {
  project: { id: 'p', name: 'studio' },
  networks: [{ id: 'n', name: 'sessions', shared: false, subnets: [{ id: 's', name: 's', cidr: '192.0.2.0/24', ip_version: 4 }] }],
  flavors: [
    { id: 'f1', name: 'm1.small', vcpus: 2, memory_gib: 4, disk_gib: 20, boot_from_volume: false },
    { id: 'f2', name: 'm1.standard', vcpus: 4, memory_gib: 8, disk_gib: 0, boot_from_volume: true },
  ],
  volume_types: [{ id: 't', name: 'ssd', gib_left: 300 }],
  quotas: {},
};

function load(view: View) {
  service.read.fetch.mockResolvedValue(view);
  service.discover.fetch.mockResolvedValue(discovery);
  service.save.fetch.mockImplementation(async (update: { settings: Settings }) => ({ settings: update.settings, credential_set: true }));
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe('the Virtual machines screen', () => {
  it('shows the project, every readiness check with its fix, and blocks VMs while red', async () => {
    load({ settings: settings(report(false)), credential_set: true });
    render(<SettingsScreen />);
    expect(await screen.findByText('connected:studio')).toBeTruthy();
    expect(screen.getByText('Allow image upload')).toBeTruthy();
    expect(screen.getByText('readiness_failed')).toBeTruthy();
    const vms = screen.getByRole('radio', { name: 'runtime_vms' }) as HTMLInputElement;
    const both = screen.getByRole('radio', { name: 'runtime_both' }) as HTMLInputElement;
    expect(vms.disabled && both.disabled).toBe(true);
    expect(screen.getByRole('button', { name: 'request_copy' })).toBeTruthy();
  });

  it('fills a size row from the flavor picked', async () => {
    load({ settings: settings(report(true)), credential_set: true });
    render(<SettingsScreen />);
    const flavor = (await screen.findAllByRole('combobox', { name: 'flavor' }))[0];
    fireEvent.change(flavor, { target: { value: 'f1' } });
    expect((screen.getByRole('spinbutton', { name: 'vcpus' }) as HTMLInputElement).value).toBe('2');
    expect((screen.getByRole('spinbutton', { name: 'memory' }) as HTMLInputElement).value).toBe('4');
  });

  it('asks before VMs only, saying when it was checked, and saves with the confirmation', async () => {
    load({ settings: settings(report(true, nowSecs() - 5 * 60)), credential_set: true });
    render(<SettingsScreen />);
    const vms = (await screen.findByRole('radio', { name: 'runtime_vms' })) as HTMLInputElement;
    expect(vms.disabled).toBe(false);
    fireEvent.click(vms);
    fireEvent.click(screen.getByRole('button', { name: 'save' }));
    expect(await screen.findByRole('dialog')).toBeTruthy();
    expect(screen.getByText('confirm_checked:5')).toBeTruthy();
    expect(service.check.fetch).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('button', { name: 'confirm_yes' }));
    await waitFor(() => expect(service.save.fetch).toHaveBeenCalled());
    const update = service.save.fetch.mock.calls[0][0];
    expect(update.settings.runtime).toBe('vms');
    expect(update.confirm_vms_only).toBe(true);
  });

  it('checks again first when the green check is older than 30 minutes', async () => {
    load({ settings: settings(report(true, nowSecs() - 45 * 60)), credential_set: true });
    const fresh = report(true);
    service.check.fetch.mockResolvedValue({ report: fresh });
    render(<SettingsScreen />);
    fireEvent.click(await screen.findByRole('radio', { name: 'runtime_vms' }));
    service.read.fetch.mockResolvedValue({ settings: { ...settings(fresh), runtime: 'pods' }, credential_set: true });
    fireEvent.click(screen.getByRole('button', { name: 'save' }));
    await waitFor(() => expect(service.check.fetch).toHaveBeenCalled());
    expect(service.save.fetch).not.toHaveBeenCalled();
  });

  it('follows a check that runs in the background until its report is in', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      load({ settings: settings(report(false)), credential_set: true });
      const fresh = report(true);
      service.check.fetch.mockResolvedValue({ report: report(false), running: true, started_at: nowSecs() });
      service.readiness.fetch
        .mockResolvedValueOnce({ report: report(false), running: true })
        .mockResolvedValue({ report: fresh, running: false });
      render(<SettingsScreen />);
      fireEvent.click(await screen.findByRole('button', { name: 'check' }));
      expect(await screen.findByText('check_running')).toBeTruthy();
      service.read.fetch.mockResolvedValue({ settings: settings(fresh), credential_set: true });
      await vi.advanceTimersByTimeAsync(10_000);
      await waitFor(() => expect(screen.getByText(/readiness_green/)).toBeTruthy());
      expect(service.readiness.fetch).toHaveBeenCalledTimes(2);
      expect(screen.queryByText('check_running')).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it('connects with the identity URL and credential and shows the project', async () => {
    load({ settings: null, credential_set: false });
    service.connect.fetch.mockResolvedValue({ settings: settings(), credential_set: true, discovery });
    render(<SettingsScreen />);
    fireEvent.change(await screen.findByLabelText('auth'), { target: { value: 'https://keystone.example.com/v3' } });
    fireEvent.change(screen.getByLabelText('credential'), { target: { value: 'id' } });
    fireEvent.change(screen.getByLabelText('secret'), { target: { value: 'secret' } });
    fireEvent.click(screen.getByRole('button', { name: 'connect' }));
    await waitFor(() => expect(service.connect.fetch).toHaveBeenCalledWith({
      auth_url: 'https://keystone.example.com/v3', application_credential_id: 'id', application_credential_secret: 'secret',
    }));
    expect(await screen.findByText('connected:studio')).toBeTruthy();
    expect((screen.getByRole('radio', { name: 'runtime_both' }) as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByText('readiness_missing')).toBeTruthy();
  });
});
