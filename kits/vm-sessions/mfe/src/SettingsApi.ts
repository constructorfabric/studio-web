import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';

export interface Settings {
  /** Studio detects it (readiness check) when absent. */
  backend_ip?: string;
  /**
   * The backend's network when its address moves (a private IPv4 CIDR, at most
   * a /16); the session group admits it instead of `backend_ip`. Never derived:
   * absent keeps the stored value, "" clears it.
   */
  backend_cidr?: string;
  workspace_gib: number;
  default_size: string;
  gpu_organizations: string[];
  sizes: Record<string, SizeSettings>;
  provider: Record<string, string | number>;
  /** Where a session may connect beside the backend; absent, egress stays open (#1224). */
  egress_allow?: { cidr: string; protocol?: 'tcp' | 'udp'; ports: number[] }[];
  /** The base URL a VM reaches Studio's session API on; Studio manages it when absent. */
  gateway_url?: string;
  /** Where the platform runs IDE sessions; absent means pods (ADR-0096 amendment). */
  runtime?: SessionRuntime;
  /** The last readiness check, written only by the check (ADR-0096 amendment 2026-12-29). */
  readiness?: ReadinessReport;
}

/** One size as stored; the screen edits name, vCPUs, memory and flavor and keeps the rest. */
export interface SizeSettings {
  vcpus?: number;
  memory_gib?: number;
  flavor?: string | null;
  [other: string]: unknown;
}

export type SessionRuntime = 'pods' | 'vms' | 'both';

export interface ReadinessCheck {
  id: string;
  ok: boolean;
  detail: string;
  fix?: string;
  /** Not ok, but not blocking either: the probe VM did not finish booting in time (a slow cloud). */
  warning?: boolean;
}

export interface ReadinessReport {
  /** Seconds since the epoch. */
  checked_at: number;
  ok: boolean;
  fingerprint: string;
  checks: ReadinessCheck[];
  /** A request for the infrastructure team the network check wrote, plain text. */
  request?: string;
}

export interface View {
  settings: Settings | null;
  credential_set: boolean;
}

export interface Update {
  settings: Settings;
  application_credential_id?: string;
  application_credential_secret?: string;
  /** Required true to choose vms. */
  confirm_vms_only?: boolean;
}

export interface CloudFlavor {
  id: string;
  name: string;
  vcpus: number;
  memory_gib: number;
  disk_gib: number;
  boot_from_volume: boolean;
}

export interface Discovery {
  project: { id: string; name: string };
  networks: { id: string; name: string; shared: boolean; subnets: { id: string; name: string; cidr: string; ip_version: number }[] }[];
  flavors: CloudFlavor[];
  volume_types: { id: string; name: string; gib_left?: number }[];
  quotas: { cores_left?: number; memory_gib_left?: number; instances_left?: number; volume_gib_left?: number; volumes_left?: number };
}

export interface ConnectRequest {
  auth_url: string;
  application_credential_id?: string;
  application_credential_secret?: string;
}

export interface Connected {
  settings: Settings;
  credential_set: boolean;
  discovery: Discovery;
}

export interface ReadinessView {
  /** The last finished check. */
  report: ReadinessReport | null;
  /** A check is running on the backend (a probe VM boots); `report` is the previous one. */
  running?: boolean;
  /** Seconds since the epoch. */
  started_at?: number | null;
  /** Where the running check is, in the backend's words (the probe VM's boot volume being made, the VM booting, ...). */
  phase?: string | null;
  /** Why the last check's report could not be saved. */
  error?: string | null;
}

/** The guest image sync job (`GET /session-image-sync`, the backend's `SyncStatus`). */
export interface ImageSyncStatus {
  state: 'idle' | 'running' | 'succeeded' | 'failed' | 'cancelled';
  phase?: string;
  artifact?: string;
  bytes_done: number;
  /** Unknown until the registry says how big the disk is. */
  bytes_total?: number;
  attempt: number;
  error?: string;
  started_at_epoch_secs?: number;
  finished_at_epoch_secs?: number;
}

export interface ImageSyncView {
  sync: ImageSyncStatus;
  /** The image launches boot where the settings leave it to Studio. */
  pinned: { image_id: string; sha512: string; artifact: string } | null;
}

export class SettingsApi extends BaseApiService {
  constructor() {
    const rest = new RestProtocol({ timeout: 120000 });
    super({ baseURL: '/cf/studio-kits/v1' }, rest, new RestEndpointProtocol(rest));
  }

  readonly read = this.protocol(RestEndpointProtocol).query<View>('/session-settings');
  readonly save = this.protocol(RestEndpointProtocol).mutation<View, Update>('PUT', '/session-settings');
  readonly discover = this.protocol(RestEndpointProtocol).query<Discovery>('/session-settings/discovery');
  readonly connect = this.protocol(RestEndpointProtocol).mutation<Connected, ConnectRequest>('POST', '/session-settings/connect');
  readonly readiness = this.protocol(RestEndpointProtocol).query<ReadinessView>('/session-settings/readiness');
  readonly check = this.protocol(RestEndpointProtocol).mutation<ReadinessView, void>('POST', '/session-settings/readiness');
  readonly imageSync = this.protocol(RestEndpointProtocol).query<ImageSyncView>('/session-image-sync');
}
