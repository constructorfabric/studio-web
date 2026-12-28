/**
 * What the IDE kit's "Downloads to review" block reads and writes: studio-theia's
 * reviewed downloads out of IDE sessions (#1305), through the gateway (`/cf`)
 * with the gear named in every path. A reviewer's (`transfer.review`): for
 * anybody else the list answers nothing to decide.
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';

/** `pending`, `approved`, `declined` or `served`. */
export type DownloadState = 'pending' | 'approved' | 'declined' | 'served';

/** Whether its reviewer can read the file's beginning: a text file's is kept while it is pending. */
export type PreviewState = 'kept' | 'binary' | 'not_kept';

/** One download request (`DownloadDto`). */
export interface Download {
  id: string;
  organization_id: string;
  project_id: string;
  /** The file in the session's workspace. */
  path: string;
  bytes: number;
  sha256: string;
  requested_by: string;
  /** RFC 3339. */
  requested_at: string | null;
  reason: string | null;
  state: DownloadState;
  decided_by: string | null;
  decided_at: string | null;
  note: string | null;
  served_at: string | null;
  expires_at: string | null;
  /** How many times the person was already served the same content. */
  already_downloaded: number;
  preview: PreviewState;
  /** Set for a file of a build's outputs (a CI artifact, or a release's `asset`); absent for a session's file. */
  output_id?: string | null;
  asset?: string | null;
}

export interface DownloadList {
  items: Download[];
}

/** The beginning of a pending download's text file (`DownloadPreviewDto`). */
export interface DownloadPreview {
  download_id: string;
  path: string;
  bytes: number;
  /** At most 256 KiB of it. */
  text: string;
  /** The file goes on past `text`. */
  truncated: boolean;
}

/** A ticket for one reading of a preview (`PreviewTicketDto`): good for a minute, for this reviewer, request and sign-in session. */
export interface PreviewTicket {
  ticket: string;
  /** RFC 3339. */
  expires_at: string | null;
}

export type DecisionAction = 'approve' | 'decline';

export interface DecisionBody {
  action: DecisionAction;
  /** Required to decline. */
  note?: string;
}

const DOWNLOADS = '/studio-theia/v1/transfers/downloads';
const q = (params: Record<string, string>) => new URLSearchParams(params).toString();

export class TransfersApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    // The gateway prefix: every path below names its gear.
    super({ baseURL: '/cf' }, restProtocol, restEndpoints);
  }

  /** Others' pending requests the caller may decide; none for a caller who does not review. Read with `staleTime: 0`. */
  readonly toReview = this.protocol(RestEndpointProtocol).queryWith<DownloadList, { organizationId: string }>(
    ({ organizationId }) => `${DOWNLOADS}?${q({ organization_id: organizationId, review: 'true' })}`
  );

  /** A ticket for one reading of a pending text file's beginning: ask right before `preview`. */
  previewTicket(organizationId: string, downloadId: string) {
    return this.protocol(RestEndpointProtocol).mutation<PreviewTicket, void>(
      'POST',
      `${DOWNLOADS}/${encodeURIComponent(downloadId)}/preview-ticket?${q({ organization_id: organizationId })}`
    );
  }

  /** A pending text file's beginning, with a ticket the read spends; each read is in the organization's audit. Read with `staleTime: 0`. */
  readonly preview = this.protocol(RestEndpointProtocol).queryWith<
    DownloadPreview,
    { organizationId: string; downloadId: string; ticket: string }
  >(
    ({ organizationId, downloadId, ticket }) =>
      `${DOWNLOADS}/${encodeURIComponent(downloadId)}/preview?${q({ organization_id: organizationId, ticket })}`
  );

  /** Approve or decline (with a note) a pending request. */
  decide(organizationId: string, downloadId: string) {
    return this.protocol(RestEndpointProtocol).mutation<Download, DecisionBody>(
      'POST',
      `${DOWNLOADS}/${encodeURIComponent(downloadId)}/decision?${q({ organization_id: organizationId })}`
    );
  }
}
