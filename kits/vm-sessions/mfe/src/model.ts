import type { CloudFlavor, ReadinessReport, SessionRuntime, Settings, SizeSettings, Update } from './SettingsApi';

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

/** The settings to save, or an error naming what is wrong (`size`, `egress`). */
export function updateOf(
  state: FormState,
  options: { credential?: { id: string; secret: string }; confirmVmsOnly?: boolean } = {},
): Update {
  const { credential } = options;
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
      ...(state.backend_ip.trim() ? { backend_ip: state.backend_ip.trim() } : {}),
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

/** Why Both or Virtual machines only cannot be chosen now, as a message key; null when they can. */
export function runtimeBlock(report: ReadinessReport | null | undefined): 'readiness_missing' | 'readiness_failed' | null {
  if (!report) return 'readiness_missing';
  return report.ok ? null : 'readiness_failed';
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
  const failing = report.checks.filter((c) => !c.ok);
  if (!report.request) return [intro, '', ...lines(failing)].join('\n');
  const others = failing.filter((c) => !pathCheck(c.id));
  return [report.request, ...(others.length ? ['', intro, '', ...lines(others)] : [])].join('\n');
}
