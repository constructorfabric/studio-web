import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { GuestImage, GuestImagesView, ReadinessReport, Settings, View } from './SettingsApi';

const { service } = vi.hoisted(() => ({
  service: {
    read: { fetch: vi.fn() },
    save: { fetch: vi.fn() },
    discover: { fetch: vi.fn() },
    connect: { fetch: vi.fn() },
    readiness: { fetch: vi.fn() },
    check: { fetch: vi.fn() },
    imageSync: { fetch: vi.fn() },
    images: { fetch: vi.fn() },
    chooseImage: { fetch: vi.fn() },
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

/** A runtime option of the segmented control. */
const option = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement;
const findOption = async (name: string) => (await screen.findByRole('button', { name })) as HTMLButtonElement;
const isDisabled = (el: HTMLElement) => (el as HTMLButtonElement).disabled || el.getAttribute('aria-disabled') === 'true' || el.hasAttribute('data-disabled');
const stepStatus = (step: string) => document.querySelector(`[data-step="${step}"] [data-step-status]`)?.textContent;

function load(view: View) {
  service.imageSync.fetch.mockResolvedValue({ sync: { state: 'idle', bytes_done: 0, attempt: 0 }, pinned: null });
  service.images.fetch.mockResolvedValue({ image_mode: 'follow_release', items: [], total: 0, effective_image: 'x' });
  service.read.fetch.mockResolvedValue(view);
  service.discover.fetch.mockResolvedValue(discovery);
  service.save.fetch.mockImplementation(async (update: { settings: Settings }) => ({ settings: update.settings, credential_set: true }));
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe('the Virtual machines screen', () => {
  it('folds a connected cloud to one line, and opens it again on Change', async () => {
    load({ settings: settings(report(true)), credential_set: true });
    render(<SettingsScreen />);
    expect(await screen.findByText('cloud_summary:OpenStack,studio')).toBeTruthy();
    expect(stepStatus('vm-cloud')).toBe('status_connected');
    expect(screen.queryByLabelText('auth')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'change' }));
    expect((screen.getByLabelText('auth') as HTMLInputElement).value).toBe('https://keystone.example.com/v3');
    expect(screen.getByText('connected:studio')).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'change_cancel' }));
    expect(screen.getByText('cloud_summary:OpenStack,studio')).toBeTruthy();
  });

  it('lists readiness as a checklist, a failing check’s fix under Details, and blocks VMs while red with the reason', async () => {
    load({ settings: settings(report(false)), credential_set: true });
    render(<SettingsScreen />);
    await screen.findByText('cloud_summary:OpenStack,studio');
    expect(stepStatus('vm-readiness')).toBe('status_issues:1');
    const image = document.querySelector('[data-check="image"]') as HTMLElement;
    expect(image.textContent).toContain('not in Glance');
    expect(screen.queryByText('Allow image upload')).toBeNull();
    fireEvent.click(image.querySelector('button[aria-expanded]') as HTMLElement);
    expect(screen.getByText('Allow image upload')).toBeTruthy();
    // A passing check with nothing more to say has no Details.
    expect(document.querySelector('[data-check="cloud"] button[aria-expanded]')).toBeNull();
    expect(document.querySelector('[data-runtime-reason]')?.textContent).toBe('readiness_failed');
    expect(isDisabled(option('runtime_vms')) && isDisabled(option('runtime_both'))).toBe(true);
    expect(option('runtime_vms').title).toBe('readiness_failed');
    expect(screen.getByRole('button', { name: 'request_copy' })).toBeTruthy();
  });

  it('blocks Both and VMs only on a failing closed egress check, its title localized and its fix under Details', async () => {
    const open: ReadinessReport = {
      ...report(true),
      ok: false,
      checks: [
        ...report(true).checks,
        {
          id: 'closed_egress',
          ok: false,
          detail: 'this edition closes session egress, and egress_allow is not set: the session security group keeps an open egress rule',
          fix: 'This edition closes session egress: set egress_allow (DNS, the session API at gateway_url, the installation Git and mirrors) in Advanced',
        },
      ],
    };
    load({ settings: { ...settings(open), runtime: 'pods' }, credential_set: true });
    render(<SettingsScreen />);
    await screen.findByText('cloud_summary:OpenStack,studio');
    expect(stepStatus('vm-readiness')).toBe('status_issues:1');
    const row = document.querySelector('[data-check="closed_egress"]') as HTMLElement;
    expect(row.textContent).toContain('check_closed_egress');
    fireEvent.click(row.querySelector('button[aria-expanded]') as HTMLElement);
    expect(row.textContent).toContain('set egress_allow');
    expect(document.querySelector('[data-runtime-reason]')?.textContent).toBe('readiness_failed');
    expect(isDisabled(option('runtime_both'))).toBe(true);
    expect(isDisabled(option('runtime_vms'))).toBe(true);
    expect(option('runtime_both').title).toBe('readiness_failed');
  });

  it('shows a slow probe boot as a warning with its text, and still lets Both and VMs only be chosen', async () => {
    const slow: ReadinessReport = {
      ...report(true),
      ok: false,
      checks: [
        ...report(true).checks,
        {
          id: 'backend_path',
          ok: false,
          warning: true,
          detail: 'the probe VM did not finish booting within 13 min (boot volume from a 16 GiB image)',
          fix: 'Nothing to ask the infrastructure team for',
        },
      ],
    };
    load({ settings: settings(slow), credential_set: true });
    render(<SettingsScreen />);
    await screen.findByText('cloud_summary:OpenStack,studio');
    expect(stepStatus('vm-readiness')).toBe('status_warnings:1');
    const path = document.querySelector('[data-check="backend_path"]') as HTMLElement;
    expect(path.getAttribute('data-warning')).toBe('true');
    expect(path.textContent).toContain('did not finish booting within 13 min');
    expect(document.querySelector('[data-runtime-reason]')).toBeNull();
    expect(isDisabled(option('runtime_vms')) || isDisabled(option('runtime_both'))).toBe(false);
    // Nothing to send the infrastructure team.
    expect(screen.queryByRole('button', { name: 'request_copy' })).toBeNull();
  });

  it('shortens a long image reference in a check, and copies it whole', async () => {
    const digest = `sha256:${'a'.repeat(64)}`;
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.assign(navigator, { clipboard: { writeText } });
    load({
      settings: settings({ ...report(true), checks: [{ id: 'image', ok: true, detail: `pinned ${digest}` }] }),
      credential_set: true,
    });
    render(<SettingsScreen />);
    const copy = await screen.findByRole('button', { name: /^copy_value:/ });
    expect(document.querySelector('[data-check="image"] code')?.textContent).toBe('sha256:aaaaaaa…aaaaaaaa');
    fireEvent.click(copy);
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(digest));
    expect(await screen.findByText('copied')).toBeTruthy();
  });

  it('shows the guest image upload as a progress bar, and reads it again while it runs', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      load({ settings: settings(report(false)), credential_set: true });
      service.imageSync.fetch
        .mockResolvedValueOnce({ sync: { state: 'running', phase: 'upload', bytes_done: 512 * 1024 * 1024, bytes_total: 2 * 1024 * 1024 * 1024, attempt: 1 }, pinned: null })
        .mockResolvedValue({ sync: { state: 'succeeded', bytes_done: 2 * 1024 * 1024 * 1024, bytes_total: 2 * 1024 * 1024 * 1024, attempt: 1 }, pinned: null });
      render(<SettingsScreen />);
      const bar = await screen.findByRole('progressbar');
      expect(bar.getAttribute('aria-valuenow')).toBe('25');
      expect(document.querySelector('[data-image-sync="running"]')?.textContent).toContain('sync_bytes:512.0 MiB,2.0 GiB');
      await vi.advanceTimersByTimeAsync(3_500);
      await waitFor(() => expect(screen.queryByRole('progressbar')).toBeNull());
      expect(service.imageSync.fetch).toHaveBeenCalledTimes(2);
    } finally {
      vi.useRealTimers();
    }
  });

  it('aligns the sizes with their units, one size counted in the step’s chip', async () => {
    load({ settings: settings(report(true)), credential_set: true });
    render(<SettingsScreen />);
    await screen.findByText('cloud_summary:OpenStack,studio');
    expect(stepStatus('vm-sizes')).toBe('status_sizes:1');
    expect(screen.getByText('unit_vcpu')).toBeTruthy();
    expect(screen.getByText('unit_gib')).toBeTruthy();
  });

  it('keeps Advanced folded until it is asked for', async () => {
    load({ settings: settings(report(true)), credential_set: true });
    render(<SettingsScreen />);
    const toggle = await screen.findByRole('button', { name: /advanced/ });
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    expect(screen.queryByLabelText('disk')).toBeNull();
    fireEvent.click(toggle);
    expect((screen.getByLabelText('disk') as HTMLInputElement).value).toBe('20');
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
    const vms = await findOption('runtime_vms');
    expect(isDisabled(vms)).toBe(false);
    fireEvent.click(vms);
    expect(vms.getAttribute('aria-pressed')).toBe('true');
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
    fireEvent.click(await findOption('runtime_vms'));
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
    // Connected, the cloud folds to its summary.
    expect(await screen.findByText('cloud_summary:OpenStack,studio')).toBeTruthy();
    expect(isDisabled(option('runtime_both'))).toBe(true);
    expect(document.querySelector('[data-runtime-reason]')?.textContent).toBe('readiness_missing');
    expect(stepStatus('vm-readiness')).toBe('status_not_checked');
  });

  describe('the backend network under Advanced', () => {
    const openAdvanced = async () => fireEvent.click(await screen.findByRole('button', { name: /advanced/ }));
    const field = (name: string) => screen.getByLabelText(name) as HTMLInputElement;
    const saved = () => (service.save.fetch.mock.lastCall?.[0] as { settings: Settings }).settings;

    it('shows the stored network with its help, and saves a new one', async () => {
      load({ settings: { ...settings(report(true)), backend_cidr: '10.0.30.0/24' }, credential_set: true });
      render(<SettingsScreen />);
      await openAdvanced();
      expect(field('backend_cidr').value).toBe('10.0.30.0/24');
      expect(screen.getByText('backend_cidr_help')).toBeTruthy();
      fireEvent.change(field('backend_cidr'), { target: { value: '10.0.30.0/23' } });
      fireEvent.click(screen.getByRole('button', { name: 'save' }));
      await waitFor(() => expect(service.save.fetch).toHaveBeenCalled());
      expect(saved().backend_cidr).toBe('10.0.30.0/23');
    });

    it('leaves a stored network out of an unrelated save, so one set elsewhere since stays', async () => {
      load({ settings: { ...settings(report(true)), backend_ip: '10.0.0.1', backend_cidr: '10.0.30.0/023' }, credential_set: true });
      render(<SettingsScreen />);
      await openAdvanced();
      fireEvent.change(screen.getByLabelText('disk'), { target: { value: '30' } });
      fireEvent.click(screen.getByRole('button', { name: 'save' }));
      await waitFor(() => expect(service.save.fetch).toHaveBeenCalled());
      expect(saved().workspace_gib).toBe(30);
      expect('backend_cidr' in saved()).toBe(false);
      expect('backend_ip' in saved()).toBe(false);
    });

    it('clears the network with ""', async () => {
      load({ settings: { ...settings(report(true)), backend_cidr: '10.0.30.0/23' }, credential_set: true });
      render(<SettingsScreen />);
      await openAdvanced();
      fireEvent.change(field('backend_cidr'), { target: { value: '' } });
      fireEvent.click(screen.getByRole('button', { name: 'save' }));
      await waitFor(() => expect(service.save.fetch).toHaveBeenCalled());
      expect(saved().backend_cidr).toBe('');
    });

    it('says what is wrong with a network once left, and refuses to save it', async () => {
      load({ settings: settings(report(true)), credential_set: true });
      render(<SettingsScreen />);
      await openAdvanced();
      fireEvent.change(field('backend_cidr'), { target: { value: '10.0.31.0/23' } });
      expect(screen.queryByRole('alert')).toBeNull();
      fireEvent.blur(field('backend_cidr'));
      expect(screen.getByRole('alert').textContent).toBe('invalid_cidr_host_bits:10.0.30.0/23');
      expect(field('backend_cidr').getAttribute('aria-invalid')).toBe('true');
      fireEvent.click(screen.getByRole('button', { name: 'save' }));
      expect(await screen.findByText('invalid_cidr_host_bits:10.0.30.0/23', { selector: 'output' })).toBeTruthy();
      expect(service.save.fetch).not.toHaveBeenCalled();
    });

    it('refuses a network in the address field, offers to move it, and moves it on blur when its field is free', async () => {
      load({ settings: { ...settings(report(true)), backend_cidr: '10.0.40.0/24' }, credential_set: true });
      render(<SettingsScreen />);
      await openAdvanced();
      fireEvent.change(field('backend'), { target: { value: '10.0.30.0/23' } });
      expect(document.querySelector('[data-backend-network]')?.textContent).toContain('backend_is_network');
      fireEvent.click(screen.getByRole('button', { name: 'save' }));
      expect(await screen.findByText('backend_is_network', { selector: 'output' })).toBeTruthy();
      expect(service.save.fetch).not.toHaveBeenCalled();
      // Its own field holds a network already: blur leaves both; the button moves it.
      fireEvent.blur(field('backend'));
      expect(field('backend').value).toBe('10.0.30.0/23');
      fireEvent.click(screen.getByRole('button', { name: 'backend_move' }));
      expect(field('backend').value).toBe('');
      expect(field('backend_cidr').value).toBe('10.0.30.0/23');
      // The field free, a network typed as the address moves on blur.
      fireEvent.change(field('backend_cidr'), { target: { value: '' } });
      fireEvent.change(field('backend'), { target: { value: '10.0.50.0/24' } });
      fireEvent.blur(field('backend'));
      expect(field('backend_cidr').value).toBe('10.0.50.0/24');
      fireEvent.click(screen.getByRole('button', { name: 'save' }));
      await waitFor(() => expect(service.save.fetch).toHaveBeenCalled());
      expect(saved().backend_cidr).toBe('10.0.50.0/24');
      expect(saved().backend_ip).toBeUndefined();
    });

    it('refuses an address field that is not IPv4', async () => {
      load({ settings: settings(report(true)), credential_set: true });
      render(<SettingsScreen />);
      await openAdvanced();
      fireEvent.change(field('backend'), { target: { value: 'backend.example.com' } });
      fireEvent.blur(field('backend'));
      expect(screen.getByRole('alert').textContent).toBe('invalid_backend');
      fireEvent.click(screen.getByRole('button', { name: 'save' }));
      expect(await screen.findByText('invalid_backend', { selector: 'output' })).toBeTruthy();
      expect(service.save.fetch).not.toHaveBeenCalled();
    });

    it('offers the network the Backend → VM check suggests in one click', async () => {
      const moved: ReadinessReport = {
        ...report(true),
        checks: [{
          id: 'backend_path',
          ok: true,
          detail: 'the VM sees the backend connect from 10.0.31.4; the address changed from 10.0.30.4',
          fix: 'Set backend_cidr to 10.0.30.0/23 (the /23 around it) so the session group admits the network the backend\'s traffic leaves from',
        }],
      };
      load({ settings: settings(moved), credential_set: true });
      render(<SettingsScreen />);
      fireEvent.click(await screen.findByRole('button', { name: 'cidr_use:10.0.30.0/23' }));
      expect(field('backend_cidr').value).toBe('10.0.30.0/23');
      expect(screen.getByText('cidr_used:10.0.30.0/23')).toBeTruthy();
      // Taken, it is no longer offered.
      expect(screen.queryByRole('button', { name: 'cidr_use:10.0.30.0/23' })).toBeNull();
    });
  });
  describe('the guest image section', () => {
    const image = (id: string, extra: Partial<GuestImage> = {}): GuestImage => ({
      id,
      name: `cf-studio-session-vm-${id}`,
      release: `sha-${id}`,
      created_at: '2026-12-29T03:00:00Z',
      size: 3 * 1024 ** 3,
      disk_format: 'qcow2',
      status: 'active',
      firmware_hints: true,
      studio: true,
      this_release: false,
      chosen: false,
      last_good: false,
      booted: false,
      ...extra,
    });
    const images = (extra: Partial<GuestImagesView> = {}): GuestImagesView => ({
      image_mode: 'follow_release',
      total: 2,
      release: 'sha-new',
      effective_image: 'old',
      last_good_image: 'old',
      items: [
        image('new', { status: 'queued', this_release: true, size: undefined }),
        image('old', { last_good: true, booted: true, created_at: '2026-12-28T03:00:00Z' }),
      ],
      ...extra,
    });
    const row = (id: string) => document.querySelector(`[data-image="${id}"]`) as HTMLElement;

    it('lists the images, marks the one in use and warns that sessions fall back to the last good one', async () => {
      load({ settings: settings(report(true)), credential_set: true });
      service.images.fetch.mockResolvedValue(images());
      render(<SettingsScreen />);
      await waitFor(() => expect(document.querySelector('[data-image-section]')).toBeTruthy());
      expect(document.querySelector('[data-image-notice]')?.textContent).toBe('image_fallback:sha-new,sha-old');
      expect((document.querySelector('[data-image-mode="follow_release"]') as HTMLInputElement).checked).toBe(true);
      expect(row('old').textContent).toContain('2026-12-28');
      expect(row('old').textContent).toContain('3.0 GiB');
      expect(row('old').textContent).toContain('qcow2');
      expect(row('old').querySelector('[data-mark="booted"]')).toBeTruthy();
      expect(row('old').querySelector('[data-mark="last_good"]')).toBeTruthy();
      expect(row('new').querySelector('[data-mark="this_release"]')).toBeTruthy();
      // Only an active image can be chosen.
      expect(row('new').querySelector('[data-use-image]')).toBeNull();
      expect(row('old').querySelector('[data-use-image]')).toBeTruthy();
    });

    it('pins an image with Use and follows the release again from the radio', async () => {
      load({ settings: settings(report(true)), credential_set: true });
      service.images.fetch.mockResolvedValue(images());
      const pinned = images({
        image_mode: 'pinned',
        pinned_image: 'old',
        items: [image('new', { this_release: true }), image('old', { chosen: true, booted: true })],
      });
      service.chooseImage.fetch.mockResolvedValueOnce(pinned).mockResolvedValueOnce(images({ effective_image: 'new', items: [image('new', { this_release: true, booted: true })] }));
      render(<SettingsScreen />);
      await waitFor(() => expect(row('old')).toBeTruthy());
      fireEvent.click(row('old').querySelector('[data-use-image]') as HTMLElement);
      await waitFor(() => expect(service.chooseImage.fetch).toHaveBeenCalledWith({ mode: 'pinned', image_id: 'old' }));
      expect(await screen.findByText('image_chosen:sha-old', { selector: 'output' })).toBeTruthy();
      expect((document.querySelector('[data-image-mode="pinned"]') as HTMLInputElement).checked).toBe(true);
      // The chosen image is marked and not offered again; this version's image is.
      expect(row('old').querySelector('[data-mark="chosen"]')).toBeTruthy();
      expect(row('old').querySelector('[data-use-image]')).toBeNull();
      expect(document.querySelector('[data-image-notice]')?.textContent).toBe('image_pinned_newer:sha-old,sha-new');
      fireEvent.click(document.querySelector('[data-image-mode="follow_release"]') as HTMLElement);
      await waitFor(() => expect(service.chooseImage.fetch).toHaveBeenLastCalledWith({ mode: 'follow_release' }));
      expect(await screen.findByText('image_following', { selector: 'output' })).toBeTruthy();
      expect(document.querySelector('[data-image-notice]')).toBeNull();
    });

    it('asks for an image when Use a chosen image is picked before any is chosen', async () => {
      load({ settings: settings(report(true)), credential_set: true });
      service.images.fetch.mockResolvedValue(images());
      render(<SettingsScreen />);
      await waitFor(() => expect(row('old')).toBeTruthy());
      fireEvent.click(document.querySelector('[data-image-mode="pinned"]') as HTMLElement);
      expect(document.querySelector('[data-image-pick]')).toBeTruthy();
      expect(service.chooseImage.fetch).not.toHaveBeenCalled();
    });

    it('says when nothing can boot, and is not shown for KubeVirt', async () => {
      load({ settings: settings(report(true)), credential_set: true });
      service.images.fetch.mockResolvedValue(images({ effective_image: undefined, items: [] }));
      render(<SettingsScreen />);
      await waitFor(() => expect(document.querySelector('[data-image-notice]')?.textContent).toBe('image_none:sha-new'));
      cleanup();
      vi.clearAllMocks();
      load({ settings: { ...settings(), provider: { driver: 'kubevirt', namespace: 'vms', storage_class: 'fast', image: 'x' } }, credential_set: false });
      render(<SettingsScreen />);
      await screen.findByText('title');
      expect(service.images.fetch).not.toHaveBeenCalled();
      expect(document.querySelector('[data-image-section]')).toBeNull();
    });
  });
});
