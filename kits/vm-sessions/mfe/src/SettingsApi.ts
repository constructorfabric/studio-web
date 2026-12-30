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
  /** Which guest image sessions boot; absent means follow_release. Set only through the image choice. */
  image_mode?: ImageMode;
  /** The image `pinned` boots, as the choice checked it. */
  pinned_image?: GuestImageRecord;
  /** The last image Studio synced and verified: launches boot it while this version's image is not ready. */
  last_good_image?: GuestImageRecord;
}

export type ImageMode = 'follow_release' | 'pinned';

/** A guest image as the settings record it. */
export interface GuestImageRecord {
  image: string;
  sha512: string;
  artifact?: string;
  revision?: string;
  cloud?: string;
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

/** One guest image an administrator may choose (`GET /session-images`). */
export interface GuestImage {
  id: string;
  name: string;
  /** `sha-<12 hex>` of a Studio release; absent for the administrator's own image. */
  release?: string;
  revision?: string;
  artifact?: string;
  /** ISO 8601. */
  created_at?: string;
  /** Bytes. */
  size?: number;
  disk_format?: string;
  status: string;
  /** Asks for UEFI on q35, as every image Studio publishes now does. */
  firmware_hints: boolean;
  /** A Studio guest image; false: the administrator's own. */
  studio: boolean;
  this_release: boolean;
  chosen: boolean;
  last_good: boolean;
  /** What a launch boots now. */
  booted: boolean;
}

export interface GuestImagesView {
  image_mode: ImageMode;
  pinned_image?: string;
  last_good_image?: string;
  last_good_release?: string;
  effective_image?: string;
  /** This Studio version's release. */
  release?: string;
  /** The images, newest first. */
  items: GuestImage[];
  total: number;
  /** Why the images could not be listed. */
  error?: string;
  /** How a just-chosen image was checked: against its build (`registry`) or Glance's hash alone. */
  verified_by?: 'registry' | 'glance';
}

export interface ImageChoice {
  mode: ImageMode;
  /** For pinned: the Glance image; omitted, the chosen one is checked again. */
  image_id?: string;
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
  readonly images = this.protocol(RestEndpointProtocol).query<GuestImagesView>('/session-images');
  readonly chooseImage = this.protocol(RestEndpointProtocol).mutation<GuestImagesView, ImageChoice>('PUT', '/session-images/choice');
}
