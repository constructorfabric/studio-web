import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';

export interface Settings {
  backend_ip: string;
  workspace_gib: number;
  default_size: string;
  gpu_organizations: string[];
  sizes: Record<string, unknown>;
  provider: Record<string, string | number>;
  /** Where a session may connect beside the backend; absent, egress stays open (#1224). */
  egress_allow?: { cidr: string; protocol?: 'tcp' | 'udp'; ports: number[] }[];
  /** The base URL a VM reaches Studio's session API on; absent, the cluster-internal URLs stay. */
  gateway_url?: string;
  /** Where the platform runs IDE sessions; absent means pods (ADR-0096 amendment). */
  runtime?: SessionRuntime;
}

export type SessionRuntime = 'pods' | 'vms' | 'both';

export interface View {
  settings: Settings | null;
  credential_set: boolean;
}

export interface Update {
  settings: Settings;
  application_credential_id?: string;
  application_credential_secret?: string;
}

export class SettingsApi extends BaseApiService {
  constructor() {
    const rest = new RestProtocol({ timeout: 30000 });
    super({ baseURL: '/cf/studio-kits/v1' }, rest, new RestEndpointProtocol(rest));
  }

  readonly read = this.protocol(RestEndpointProtocol).query<View>('/session-settings');
  readonly save = this.protocol(RestEndpointProtocol).mutation<View, Update>('PUT', '/session-settings');
}
