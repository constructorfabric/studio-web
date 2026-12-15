/**
 * What the organization's Connections show of its Git space (ADR-0086): an
 * owner asks the platform for one; a platform administrator approves; Studio
 * makes it. The state is the server's (`GET /git-space`), read whole.
 */

import type { GitSpaceStatusDto } from '@constructor-studio/mfe-shared';

/**
 * What the panel shows:
 * - `hidden`: no installation Git, or the organization is connected already
 *   and never asked (a connection made by hand);
 * - `ask`: it may ask (never asked);
 * - `rejected`: asked and refused, with the reason; it may ask again;
 * - `pending`, `provisioning`, `ready`, `failed`: the request's own state.
 */
export type GitSpaceView = 'hidden' | 'ask' | 'pending' | 'provisioning' | 'ready' | 'failed' | 'rejected';

export function gitSpaceView(status: GitSpaceStatusDto | null | undefined): GitSpaceView {
  if (!status) return 'hidden';
  const request = status.request ?? null;
  if (!request) return status.available && !status.connected ? 'ask' : 'hidden';
  if (request.status === 'rejected') return status.available && !status.connected ? 'rejected' : 'hidden';
  return request.status;
}

/** Whether the view offers the Request button. */
export function mayAsk(view: GitSpaceView): boolean {
  return view === 'ask' || view === 'rejected';
}

/** While a space is being made, the panel reads the status again on this beat. */
export const GIT_SPACE_POLL_MS = 5000;

/** Whether the status should be read again on its own. */
export function stillMoving(view: GitSpaceView): boolean {
  return view === 'pending' || view === 'provisioning';
}
