/**
 * Wire shapes of the studio-connector gear. Kept apart from any MFE's own
 * vocabulary: these are connections and repositories, not tenants.
 */

export interface ProviderDto {
  provider: string;
  display_name: string;
  /**
   * The provider's mark, one SVG document in `currentColor`, when its driver
   * brings one (a kit's provider): draw it with `providerIconUrl`, never as
   * markup. Absent: the client's own glyph.
   */
  icon?: string | null;
  default_base_url: string;
  instance_id: string;
  /** `source_code` | `ai` | `notification`. */
  category: string;
  credential_label: string;
  credential_hint: string;
  /**
   * `notification` providers only: the credential already fixes the channel
   * (an incoming webhook), so there is no channel to list and none to pick.
   */
  fixed_target: boolean;
  /** A connection may be stored without a credential: a public gear repository. */
  token_optional?: boolean;
  /** Made by signing in to the provider's identity provider (ADR-0049). */
  sign_in?: boolean;
  /** A connection may be made with a pasted credential. */
  pasted_key?: boolean;
  /**
   * The form a connection is made with, in the order it is drawn: the address,
   * the credential and the provider's options, as its driver describes them.
   * Absent from an older backend: the address and the credential.
   */
  fields?: ProviderFieldDto[];
  /** Who may hold a connection: anyone, only the organization, or a person first. */
  holder?: 'any' | 'organization' | 'personal';
  /** `holder` is the only one: a form offers no choice. */
  holder_fixed?: boolean;
}

/** One field of a provider's form. */
export interface ProviderFieldDto {
  /** `base_url`, `token`, or else the name of one of the connection's options. */
  name: string;
  label: string;
  kind: 'text' | 'secret' | 'url' | 'select';
  required: boolean;
  /** A sentence beside the field; empty when there is none. */
  hint: string;
  placeholder: string;
  /** A shape the value comes in that a form may help with: `kubeconfig`. */
  format?: string | null;
  /** A regular expression the whole value matches. */
  pattern?: string | null;
  max_length?: number | null;
  choices?: { value: string; label: string }[];
}

export interface ProviderListDto {
  items: ProviderDto[];
}

/** A configured source host. `GET /connections`. */
export interface ConnectionDto {
  id: string;
  owner_tenant_id: string;
  provider: string;
  label: string;
  account: string;
  base_url: string;
  scope: string;
  secret_ref: string;
  created_at_epoch_secs: number;
  /** Held above the tenant the list was asked for (`owner_tenant_id` says where). */
  inherited?: boolean;
}

export interface ConnectionListDto {
  items: ConnectionDto[];
}

/** The answer to both `POST /connections` and `POST /connections/{id}/test`. */
export interface ConnectionTestDto {
  connection: ConnectionDto;
  account: string;
  display_name?: string | null;
}

export interface CreateConnectionBody {
  provider: string;
  label: string;
  base_url?: string;
  token: string;
  /** The provider's options, as its form names them. */
  options?: Record<string, string>;
  scope: string;
  owner_tenant_id: string;
}

export interface RemoteRepoDto {
  id: string;
  name: string;
  full_path: string;
  clone_url: string;
  default_branch?: string | null;
  description?: string | null;
  visibility?: string | null;
}

export interface RemoteRepoListDto {
  items: RemoteRepoDto[];
}

/** A channel a notification connection can post to. `GET …/targets`. */
export interface NotifyTargetDto {
  /** Send this back as `target`; its shape differs per platform. */
  id: string;
  name: string;
  /** The server the channel belongs to, where the platform nests them. */
  container?: string | null;
  private: boolean;
  /** True for Zulip: a message to this target must carry a `topic`. */
  topic_required: boolean;
}

export interface NotifyTargetListDto {
  items: NotifyTargetDto[];
}

/** `POST …/messages`. Omit `target` for a `fixed_target` provider. */
export interface SendMessageBody {
  target?: string;
  text: string;
  title?: string;
  link?: string;
  topic?: string;
}

export interface SentMessageDto {
  connection_id: string;
  provider: string;
  /** Where it landed — not necessarily what was asked for. */
  target: string;
  message_id?: string | null;
}

/** A Git space request's status (ADR-0087). */
export type GitSpaceStatus = 'pending' | 'provisioning' | 'ready' | 'failed' | 'rejected';

/** What provisioning has made so far. */
export interface GitSpaceProgressDto {
  gitea_org?: string | null;
  service_user?: string | null;
  team_id?: number | null;
  member_added: boolean;
  connection_id?: string | null;
}

/** One organization's request for a Git space in the installation Git. */
export interface GitSpaceRequestDto {
  organization_id: string;
  organization_name: string;
  status: GitSpaceStatus;
  requested_by: string;
  requested_at: string;
  note?: string | null;
  /** The platform administrator who decided, or `auto`. */
  decided_by?: string | null;
  decided_at?: string | null;
  /** Why it was rejected. */
  reason?: string | null;
  /** Why the last provisioning attempt stopped. */
  last_error?: string | null;
  run_id?: string | null;
  progress: GitSpaceProgressDto;
  updated_at: string;
}

export interface GitSpaceRequestListDto {
  items: GitSpaceRequestDto[];
  total: number;
}

/** `POST /git-space-requests/decide`: a platform administrator's decision. */
export interface GitSpaceDecisionBody {
  organization_id: string;
  /** `approve` also retries a failed request. */
  decision: 'approve' | 'reject';
  /** Required with `reject`. */
  reason?: string;
}

/** `GET /git-space?organization_id=`: whether the organization can ask, and its request. */
export interface GitSpaceStatusDto {
  organization_id: string;
  /** The platform has an installation Git. */
  available: boolean;
  /** The organization holds a connection to it already. */
  connected: boolean;
  request?: GitSpaceRequestDto | null;
}

/** The installation Git as the platform administrator sees it. */
export interface GitSpaceInstallationDto {
  connection_id: string;
  /** `deployment_secret` (read-only) or `platform_admin`. */
  source: string;
  label?: string | null;
  base_url?: string | null;
  org?: string | null;
  provisioner: boolean;
  updated_at?: string | null;
}

export interface GitSpaceSettingsDto {
  installation?: GitSpaceInstallationDto | null;
  auto_approve: boolean;
}

export interface GitSpaceSettingsBody {
  installation_connection_id?: string;
  auto_approve: boolean;
}
