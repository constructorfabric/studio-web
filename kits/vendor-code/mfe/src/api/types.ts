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
  /** The vendor's Vendor product project it was published from, if any. */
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
  /** The Vendor product project it is published from: recorded on the run. */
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
