/**
 * Wire shapes of `studio-vendor-code` (kits/vendor-code/backend/vendor_code/rest.rs).
 */

/** `queued` | `running` | `succeeded` | `failed` | `cancelled`: the run's state. */
export type SnapshotStatus = 'queued' | 'running' | 'succeeded' | 'failed' | 'cancelled';

/** `VendorSnapshotDto`: one snapshot an organization published, as its run has it. */
export interface VendorSnapshot {
  run_id: string;
  status: SnapshotStatus;
  source_connection_id: string;
  source_repository: string;
  git_ref: string;
  /** The company's organization. */
  target_tenant: string;
  target_connection_id: string;
  target_repository: string;
  label: string;
  company?: string | null;
  private: boolean;
  /** The vendor's project it was published from, if any. */
  project_id?: string | null;
  branch?: string | null;
  commit?: string | null;
  source_commit?: string | null;
  created_repository?: boolean | null;
  already_published?: boolean | null;
  progress?: string | null;
  summary?: string | null;
  error?: string | null;
  requested_by: string;
  created_at: string;
  finished_at?: string | null;
}

export interface VendorSnapshotList {
  items: VendorSnapshot[];
  /** Every snapshot the organization has, across pages (`?offset=&limit=`). */
  total: number;
}

/** One side of `POST /snapshots`. */
export interface SnapshotSide {
  connection_id: string;
  tenant: string;
  repository: string;
}

/** `VendorSnapshotRequest`. */
export interface PublishSnapshotBody {
  source: SnapshotSide;
  git_ref: string;
  target: SnapshotSide;
  label?: string;
  company?: string;
  private: boolean;
  /** The vendor's project it is published from: recorded on the run. */
  project_id?: string;
}

/** `VendorSnapshotAcceptedDto`. */
export interface SnapshotAccepted {
  run_id: string;
  status: string;
}

/** `GET /studio-user/v1/me/memberships`, what this screen reads of it. */
export interface MembershipList {
  items: { org_id: string }[];
}

/** `ProjectShareCopiedPartDto`: what a version copied of one part. */
export interface ShareCopiedPart {
  /** `repository` | `specifications` | `dependency-map`. */
  kind: string;
  /** `copying` | `copied` | `failed`. */
  state: string;
  source_repository?: string | null;
  git_ref?: string | null;
  source_commit?: string | null;
  target_repository?: string | null;
  branch?: string | null;
  commit?: string | null;
  run_id?: string | null;
  artifact_id?: string | null;
  content_hash?: string | null;
  files?: number | null;
  error?: string | null;
}

/** `ProjectShareVersionDto`. */
export interface ShareVersion {
  number: number;
  /** `publishing` | `published` | `failed`. */
  state: string;
  created_at: string;
  finished_at?: string | null;
  parts: ShareCopiedPart[];
  error?: string | null;
}

/** `ProjectSharePartDto`: one part of a share's selection. */
export interface SharePart {
  kind: string;
  repository?: string | null;
  git_ref?: string | null;
  name?: string | null;
}

/** `ProjectShareDto` (ADR-0086, Amendment 1): a vendor's project shared with one company. */
export interface ProjectShare {
  id: string;
  side: 'vendor' | 'company';
  vendor_organization_id: string;
  vendor_name?: string | null;
  project_id?: string | null;
  project_name?: string | null;
  company_organization_id: string;
  company_name?: string | null;
  /** `invited` | `accepted` | `declined` | `revoked`. */
  state: string;
  parts: SharePart[];
  latest_version?: number | null;
  invited_by: string;
  invited_at: string;
  answered_by?: string | null;
  answered_at?: string | null;
  revoked_at?: string | null;
  /** The company's "Work on vendor code" project, once made. */
  linked_project_id?: string | null;
  linked_version?: number | null;
  updated_at: string;
  whole_project: boolean;
  private: boolean;
  product_name?: string | null;
  newest_version?: ShareVersion | null;
  /** The company's workspace its project goes to, chosen on accept (company side; ADR-0086 Amendment 3). */
  company_workspace_id?: string | null;
  /** The accept's answer only: that workspace, and whether the accept made it. */
  workspace?: ShareWorkspace | null;
  /** The accept's answer only: why the company's project was not made now. */
  project_error?: string | null;
  /** The models the share's code may be sent to, as the vendor set them (#1307); the installation's default when absent. */
  allowed_models?: string[] | null;
  /** The company's narrowing of them: a model must be on both lists. */
  company_models?: string[] | null;
}

/**
 * `ProjectShareWorkspaceDto`: a workspace of the company organization, and
 * how it is the vendor's (`marker`: it carries the vendor's mark; `name`: the
 * name asked for; `choice`: chosen by id).
 */
export interface ShareWorkspace {
  id: string;
  name: string;
  found_by?: 'marker' | 'name' | 'choice' | null;
  created: boolean;
}

/** `ProjectShareWorkspacePlanDto`: where an invitation's project would go if accepted now. */
export interface ShareWorkspacePlan {
  /** The vendor's workspace, when the company has one. */
  workspace?: ShareWorkspace | null;
  /** The name accepting without a choice gives a new one: `<vendor> — projects`, in English. */
  default_name: string;
  workspaces: ShareWorkspace[];
}

/** Where an accepted share's project goes: another workspace by id, or the one of a name. Neither: the vendor's. */
export interface AcceptShareBody {
  workspace_id?: string;
  workspace_name?: string;
}

export interface ProjectShareList {
  items: ProjectShare[];
  total: number;
}

/** `ProjectSharePlanRowDto`: a repository of the project and the company repository it goes to. */
export interface SharePlanRow {
  connection_id: string;
  full_path: string;
  git_ref: string;
  name: string;
  target_repository?: string | null;
}

/** `ProjectSharePlanDto`: what Share project proposes for a project and a company. */
export interface SharePlan {
  project_id: string;
  company_organization_id: string;
  company_name: string;
  git_space_owner?: string | null;
  rows: SharePlanRow[];
  share_id?: string | null;
  share_state?: string | null;
  private: boolean;
  product_name?: string | null;
  offered: string[];
  selected: string[];
}

/** `ProjectShareProjectRequest`: only the rows changed from the plan. */
export interface ShareProjectBody {
  project_id: string;
  company_organization_id: string;
  repositories?: { full_path: string; name?: string; git_ref?: string }[];
  artifacts?: string[];
  private?: boolean;
  product_name?: string;
}

/** `ProjectShareProjectDto`. */
export interface ShareProjectAccepted {
  share: ProjectShare;
  version: ShareVersion;
}
