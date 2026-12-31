import type { CloudFlavor, GuestImage, GuestImagesView, ImageSyncStatus, ReadinessReport, SessionRuntime, Settings, SizeSettings, Update, View } from './SettingsApi';

export type Driver = 'openstack' | 'kubevirt';

/** One row of the Sizes table; `rest` keeps what the row does not edit (GPUs, standby, Windows). */
export interface SizeRow {
  name: string;
  vcpus: number;
  memory_gib: number;
  flavor: string;
  rest: Record<string, unknown>;
}

/** What the screen edits. Values Studio derives (project, security group, image) are not here: the backend keeps them. */
export interface FormState {
  driver: Driver;
  auth_url: string;
  namespace: string;
  storage_class: string;
  image: string;
  egress_policy: string;
  network: string;
  volume_type: string;
  boot_gib: number;
  workspace_gib: number;
  gpu_organizations: string;
  egress_allow: string;
  backend_ip: string;
  /** The backend's network, set by the administrator alone; empty clears it. */
  backend_cidr: string;
  gateway_url: string;
  rows: SizeRow[];
  default_size: string;
  runtime: SessionRuntime;
}

/** How old a green check may be before Virtual machines only re-checks first (the backend's limit). */
export const VMS_ONLY_FRESH_MINUTES = 30;

const runtimes: SessionRuntime[] = ['pods', 'both', 'vms'];
export { runtimes };

const text = (value: unknown): string => (value === undefined || value === null ? '' : String(value));

export function rowsOf(sizes: Record<string, SizeSettings> | undefined): SizeRow[] {
  return Object.entries(sizes ?? {}).map(([name, size]) => {
    const { vcpus, memory_gib, flavor, ...rest } = size;
    return { name, vcpus: Number(vcpus ?? 0), memory_gib: Number(memory_gib ?? 0), flavor: text(flavor), rest };
  });
}

/** The form for the stored settings; none stored starts an OpenStack connection. */
export function stateOf(settings: Settings | null): FormState {
  const provider = settings?.provider ?? {};
  const driver: Driver = provider.driver === 'kubevirt' ? 'kubevirt' : 'openstack';
  return {
    driver,
    auth_url: text(provider.auth_url),
    namespace: text(provider.namespace),
    storage_class: text(provider.storage_class),
    image: driver === 'kubevirt' ? text(provider.image) : '',
    egress_policy: text(provider.egress_policy),
    network: text(provider.network),
    volume_type: text(provider.volume_type),
    boot_gib: Number(provider.boot_gib ?? 40),
    workspace_gib: settings?.workspace_gib ?? 20,
    gpu_organizations: (settings?.gpu_organizations ?? []).join('\n'),
    egress_allow: settings?.egress_allow ? JSON.stringify(settings.egress_allow, null, 2) : '',
    backend_ip: text(settings?.backend_ip),
    backend_cidr: text(settings?.backend_cidr),
    gateway_url: text(settings?.gateway_url),
    rows: rowsOf(settings?.sizes),
    default_size: settings?.default_size ?? 'standard',
    runtime: runtimes.includes(settings?.runtime as SessionRuntime) ? (settings?.runtime as SessionRuntime) : 'pods',
  };
}

/** A row with a flavor picked from discovery: its vCPUs and memory come along. */
export function withFlavor(row: SizeRow, flavor: CloudFlavor | undefined): SizeRow {
  if (!flavor) return { ...row, flavor: '' };
  return { ...row, flavor: flavor.id, vcpus: flavor.vcpus, memory_gib: flavor.memory_gib };
}

/** A new row: the next free name, the first flavor offered. */
export function newRow(rows: SizeRow[], flavors: CloudFlavor[]): SizeRow {
  let n = rows.length + 1;
  while (rows.some((r) => r.name === `size-${n}`)) n += 1;
  return withFlavor({ name: `size-${n}`, vcpus: 2, memory_gib: 4, flavor: '', rest: {} }, flavors[0]);
}

function egressOf(value: string): Pick<Settings, 'egress_allow'> {
  const trimmed = value.trim();
  if (!trimmed) return {};
  const list = JSON.parse(trimmed) as unknown;
  if (!Array.isArray(list)) throw new Error('egress');
  return { egress_allow: list as NonNullable<Settings['egress_allow']> };
}

// ---------------------------------------------------------------- the backend's address and network

const OCTET = '(?:25[0-5]|2[0-4]\\d|1\\d\\d|[1-9]?\\d)';
const IPV4 = new RegExp(`^${OCTET}(?:\\.${OCTET}){3}$`);
/** The narrowest prefix `backend_cidr` may widen to (the backend's `WIDEST_BACKEND_PREFIX`). */
export const WIDEST_BACKEND_PREFIX = 16;
/** The private IPv4 ranges, as first and last address. */
const PRIVATE: [number, number][] = [
  [0x0a000000, 0x0affffff],
  [0xac100000, 0xac1fffff],
  [0xc0a80000, 0xc0a8ffff],
];

export const isIpv4 = (value: string): boolean => IPV4.test(value);
const toNumber = (ip: string): number => ip.split('.').reduce((n, octet) => n * 256 + Number(octet), 0);
const toIp = (n: number): string => [24, 16, 8, 0].map((shift) => Math.floor(n / 2 ** shift) % 256).join('.');
const isPrivate = (n: number) => PRIVATE.some(([first, last]) => n >= first && n <= last);

/** Whether a value typed as one address is a network instead (`10.0.30.0/23`). */
export function isNetwork(value: string): boolean {
  const [ip, bits, ...rest] = value.trim().split('/');
  // The prefix as the backend reads it: digits only, any number of them that fits a u8 (`/023` is a /23).
  return !rest.length && bits !== undefined && isIpv4(ip ?? '') && /^\d+$/.test(bits) && Number(bits) <= 255;
}

/** What is wrong with a `backend_cidr`, as the backend checks it; null when it is right (or empty, which clears it). */
export type CidrProblem = { kind: 'form' | 'prefix' | 'private' } | { kind: 'host_bits'; network: string };

export function cidrProblem(value: string): CidrProblem | null {
  const trimmed = value.trim();
  if (!trimmed) return null;
  if (!isNetwork(trimmed)) return { kind: 'form' };
  const [ip, bits] = trimmed.split('/') as [string, string];
  const prefix = Number(bits);
  if (prefix < WIDEST_BACKEND_PREFIX || prefix > 32) return { kind: 'prefix' };
  const block = 2 ** (32 - prefix);
  const address = toNumber(ip);
  const network = address - (address % block);
  if (network !== address) return { kind: 'host_bits', network: `${toIp(network)}/${prefix}` };
  if (!isPrivate(network) || !isPrivate(network + block - 1)) return { kind: 'private' };
  return null;
}

/** What is wrong with the backend address typed: not one IPv4 address, or a network; null when right or empty. */
export function backendProblem(value: string): 'network' | 'address' | null {
  const trimmed = value.trim();
  if (!trimmed || isIpv4(trimmed)) return null;
  return isNetwork(trimmed) ? 'network' : 'address';
}

/** The `backend_cidr` a readiness check suggests ("Set backend_cidr to 10.0.30.0/23 …"), if it names one. */
export function suggestedCidr(check: { detail: string; fix?: string }): string | null {
  const found = /backend_cidr to (\d{1,3}(?:\.\d{1,3}){3}\/\d{1,2})\b/.exec(`${check.fix ?? ''}\n${check.detail}`);
  return found && !cidrProblem(found[1] as string) ? (found[1] as string) : null;
}

/**
 * The settings to save, or an error naming what is wrong: `size`, `egress`,
 * `backend` (not one IPv4 address), `backend_network` (a network typed as the
 * address) or `backend_cidr`.
 */
export function updateOf(
  state: FormState,
  options: {
    credential?: { id: string; secret: string };
    confirmVmsOnly?: boolean;
    /** The form as loaded: an address field the person left as it was is not sent, so a change made elsewhere since (MCP, the check) stays. */
    initial?: FormState;
  } = {},
): Update {
  const { credential } = options;
  const initial = options.initial ?? stateOf(null);
  const backendIp = state.backend_ip.trim();
  const backendCidr = state.backend_cidr.trim();
  const ipChanged = backendIp !== initial.backend_ip.trim();
  const cidrChanged = backendCidr !== initial.backend_cidr.trim();
  if (ipChanged) {
    const backend = backendProblem(backendIp);
    if (backend) throw new Error(backend === 'network' ? 'backend_network' : 'backend');
  }
  if (cidrChanged && cidrProblem(backendCidr)) throw new Error('backend_cidr');
  const names = state.rows.map((r) => r.name.trim());
  if (!names.length || names.some((n) => !n) || new Set(names).size !== names.length || !names.includes(state.default_size)) {
    throw new Error('size');
  }
  const cloud = state.driver === 'openstack';
  const sizes: Settings['sizes'] = Object.fromEntries(
    state.rows.map((r) => [
      r.name.trim(),
      { ...r.rest, vcpus: Number(r.vcpus) || 0, memory_gib: Number(r.memory_gib) || 0, ...(cloud && r.flavor ? { flavor: r.flavor } : {}) },
    ]),
  );
  const provider: Settings['provider'] = cloud
    ? {
        driver: 'openstack',
        auth_url: state.auth_url.trim(),
        boot_gib: Number(state.boot_gib) || 40,
        ...(state.network.trim() ? { network: state.network.trim() } : {}),
        ...(state.volume_type.trim() ? { volume_type: state.volume_type.trim() } : {}),
      }
    : {
        driver: 'kubevirt',
        namespace: state.namespace.trim(),
        storage_class: state.storage_class.trim(),
        image: state.image.trim(),
        ...(state.egress_policy.trim() ? { egress_policy: state.egress_policy.trim() } : {}),
      };
  const update: Update = {
    settings: {
      provider,
      sizes,
      default_size: state.default_size,
      workspace_gib: Number(state.workspace_gib) || 20,
      gpu_organizations: state.gpu_organizations.split(/\s+/).filter(Boolean),
      ...egressOf(state.egress_allow),
      // Absent keeps the stored value: each is sent only when changed here, and an emptied
      // backend_cidr goes as "", which clears it (an emptied backend_ip is left to the check).
      ...(ipChanged && backendIp ? { backend_ip: backendIp } : {}),
      ...(cidrChanged ? { backend_cidr: backendCidr } : {}),
      ...(state.gateway_url.trim() ? { gateway_url: state.gateway_url.trim() } : {}),
      runtime: state.runtime,
    },
  };
  if (cloud && credential && (credential.id.trim() || credential.secret)) {
    update.application_credential_id = credential.id.trim();
    update.application_credential_secret = credential.secret;
  }
  if (state.runtime === 'vms' && options.confirmVmsOnly) update.confirm_vms_only = true;
  return update;
}

/** Whole minutes since the report was made. */
export function minutesAgo(report: ReadinessReport, nowMs: number): number {
  return Math.max(0, Math.floor((nowMs / 1000 - report.checked_at) / 60));
}

/** A check that refuses Both and Virtual machines only: failed, and not a warning (a slow probe boot). */
export const blocks = (check: ReadinessReport['checks'][number]): boolean => !check.ok && !check.warning;

/** Whether the report lets Both and Virtual machines only be chosen: a check ran and none blocks (the backend's rule). */
export function usable(report: ReadinessReport | null | undefined): boolean {
  return !!report && report.checks.length > 0 && !report.checks.some(blocks);
}

/** Why Both or Virtual machines only cannot be chosen now, as a message key; null when they can (warnings do not block). */
export function runtimeBlock(report: ReadinessReport | null | undefined): 'readiness_missing' | 'readiness_failed' | null {
  if (!report) return 'readiness_missing';
  return usable(report) ? null : 'readiness_failed';
}

/** Whether Virtual machines only needs a new check first. */
export function stale(report: ReadinessReport | null | undefined, nowMs: number): boolean {
  return !report || minutesAgo(report, nowMs) >= VMS_ONLY_FRESH_MINUTES;
}

/** The checks of the network paths, which the backend's own request text covers. */
const pathCheck = (id: string) => id === 'backend_path' || id === 'gateway_path' || id.startsWith('egress_');

/**
 * A request for the infrastructure team, ready to paste: the network check's own
 * request when the report carries one, then every other failing check with its fix.
 */
export function requestText(report: ReadinessReport, intro: string): string {
  const lines = (checks: ReadinessReport['checks']) =>
    checks.map((c) => `- ${c.id}: ${c.detail}${c.fix ? `\n  ${c.fix}` : ''}`);
  // A warning (a slow probe boot) asks the infrastructure team for nothing.
  const failing = report.checks.filter(blocks);
  if (!report.request) return [intro, '', ...lines(failing)].join('\n');
  const others = failing.filter((c) => !pathCheck(c.id));
  return [report.request, ...(others.length ? ['', intro, '', ...lines(others)] : [])].join('\n');
}

// ---------------------------------------------------------------- the steps' summaries

/** A step's chip: its tone and what it says, as a message key with its values. */
export interface StepStatus {
  tone: 'success' | 'warning' | 'danger' | 'secondary';
  key: string;
  values?: Record<string, string | number>;
}

/** Where the cloud stands: connected (with what to name it by), or not yet. */
export interface CloudSummary {
  connected: boolean;
  provider: 'OpenStack' | 'KubeVirt';
  /** The OpenStack project, or the KubeVirt namespace. */
  where: string;
}

/** The cloud step as stored: OpenStack once a credential is set and a project known; KubeVirt once saved with a namespace. */
export function cloudSummary(view: View | undefined, project: string | undefined): CloudSummary {
  const provider = view?.settings?.provider ?? {};
  if (provider.driver === 'kubevirt') {
    const namespace = text(provider.namespace);
    return { connected: !!namespace, provider: 'KubeVirt', where: namespace };
  }
  return { connected: !!view?.credential_set && !!view?.settings && !!project, provider: 'OpenStack', where: project ?? '' };
}

export function cloudStatus(summary: CloudSummary): StepStatus {
  return summary.connected ? { tone: 'success', key: 'status_connected' } : { tone: 'secondary', key: 'status_not_connected' };
}

/** Readiness: ready, so many issues, ready with warnings (a slow probe boot), or not checked yet. */
export function readinessStatus(report: ReadinessReport | null | undefined): StepStatus {
  if (!report) return { tone: 'secondary', key: 'status_not_checked' };
  const issues = report.checks.filter(blocks).length;
  const warnings = report.checks.filter((c) => !c.ok && c.warning).length;
  if (issues > 0 && !report.ok) return { tone: 'danger', key: 'status_issues', values: { count: issues } };
  if (warnings > 0 && !report.ok) return { tone: 'warning', key: 'status_warnings', values: { count: warnings } };
  return { tone: 'success', key: 'status_ready' };
}

export function sizesStatus(rows: SizeRow[]): StepStatus {
  return rows.length ? { tone: 'success', key: 'status_sizes', values: { count: rows.length } } : { tone: 'warning', key: 'status_no_sizes' };
}

export function runtimeStatus(runtime: SessionRuntime): StepStatus {
  return { tone: runtime === 'pods' ? 'secondary' : 'success', key: `runtime_short_${runtime}` };
}

// ---------------------------------------------------------------- a check's lines

/** A long reference in a check's words (an image digest, a hash, an id): shown shortened, copied whole. */
const LONG_REF = /\b(?:sha(?:256|512):)?[0-9a-f]{32,}\b|\S+@sha256:[0-9a-f]{64}|\S{48,}/g;

/** A piece of a check's text: words, or a reference to shorten. */
export type DetailPart = { text: string } | { ref: string; short: string };

/** `value` shortened in its middle when longer than `head + tail + 1`. */
export function shorten(value: string, head = 14, tail = 8): string {
  return value.length > head + tail + 1 ? `${value.slice(0, head)}…${value.slice(-tail)}` : value;
}

/** A check's text split into words and the references in it. */
export function detailParts(detail: string): DetailPart[] {
  const parts: DetailPart[] = [];
  let at = 0;
  for (const match of detail.matchAll(LONG_REF)) {
    const index = match.index ?? 0;
    if (index > at) parts.push({ text: detail.slice(at, index) });
    parts.push({ ref: match[0], short: shorten(match[0]) });
    at = index + match[0].length;
  }
  if (at < detail.length) parts.push({ text: detail.slice(at) });
  return parts;
}

/** How long a check's one line may be before the rest folds under Details. */
const LINE_MAX = 140;

/** A check's one line, and whether more of it (more lines, a fix) waits under Details. */
export function detailLine(detail: string, fix: string | undefined): { line: string; more: boolean } {
  const first = detail.split('\n')[0] ?? '';
  const line = first.length > LINE_MAX ? `${first.slice(0, LINE_MAX - 1)}…` : first;
  return { line, more: line !== detail || !!fix };
}

// ---------------------------------------------------------------- the guest image sync

/** Bytes as people read them: B, KiB, MiB, GiB, TiB, one decimal past KiB. */
export function formatBytes(bytes: number): string {
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
  let value = Math.max(0, bytes);
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return unit === 0 ? `${value} ${units[0]}` : `${value.toFixed(1)} ${units[unit]}`;
}

/** A running sync's progress: a percentage once the size is known. */
export function syncProgress(sync: ImageSyncStatus): { percent: number | null; done: string; total: string | null } {
  const total = sync.bytes_total && sync.bytes_total > 0 ? sync.bytes_total : null;
  return {
    percent: total ? Math.min(100, Math.round((sync.bytes_done / total) * 100)) : null,
    done: formatBytes(sync.bytes_done),
    total: total ? formatBytes(total) : null,
  };
}

// ---------------------------------------------------------------- the guest image choice

/** An image's release for a person: its release, else its name, else its id. */
export function imageLabel(image: GuestImage | undefined, id?: string): string {
  return image?.release ?? (image?.name || image?.id || id || '');
}

/** The day Glance created an image (`2026-12-29`), without reading the clock. */
export function imageDate(image: GuestImage): string {
  return image.created_at?.slice(0, 10) ?? '';
}

/** Whether the "Use" action is offered for an image: active, and not the one already chosen and booted. */
export function canUse(view: GuestImagesView, image: GuestImage): boolean {
  return image.status === 'active' && !(view.image_mode === 'pinned' && image.chosen);
}

export interface ImageNotice {
  key: 'image_fallback' | 'image_none' | 'image_pinned' | 'image_pinned_newer';
  tone: 'warning' | 'muted' | 'danger';
  values: Record<string, string>;
}

/**
 * What the Image section says above its table: following the release while
 * an older image boots (this version's is still syncing, unpublished or
 * failed), nothing to boot at all, or which image is chosen and whether this
 * version's own image is there to take.
 */
export function imageNotice(view: GuestImagesView): ImageNotice | null {
  const booted = view.items.find((i) => i.booted) ?? view.items.find((i) => i.id === view.effective_image);
  const current = view.release ?? '';
  if (view.image_mode === 'pinned') {
    const chosen = view.items.find((i) => i.chosen);
    const label = imageLabel(chosen, view.pinned_image);
    const newer = view.items.find((i) => i.this_release && i.status === 'active' && !i.chosen);
    return newer
      ? { key: 'image_pinned_newer', tone: 'muted', values: { image: label, release: imageLabel(newer) } }
      : { key: 'image_pinned', tone: 'muted', values: { image: label } };
  }
  if (!view.effective_image) return { key: 'image_none', tone: 'danger', values: { release: current } };
  if (booted && booted.studio && !booted.this_release) {
    return { key: 'image_fallback', tone: 'warning', values: { release: current, previous: imageLabel(booted, view.effective_image) } };
  }
  return null;
}
