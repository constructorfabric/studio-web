/**
 * Whether this browser may open an IDE here: the portal's side of the
 * backend's Construct Browser check (`studio-backend/src/studio_session/device.rs`).
 *
 * Where the deployment opens an IDE only in Construct Browser
 * (`env.ideRequiresConstruct`), a browser whose User-Agent lacks the
 * `Construct/<version>` product token is refused 403 `DEVICE_NOT_TRUSTED`
 * by the backend. The portal reads the same token so it offers no Open IDE
 * that would fail after the click; the backend still decides. Demo-grade, as
 * the backend's check: a User-Agent is spoofable.
 */

import { env } from './env';

/** The product token Construct Browser adds to its User-Agent, before its version. */
const CONSTRUCT_PRODUCT = 'Construct/';

/**
 * Whether `userAgent` carries `Construct/<version>` as a token of its own,
 * as the backend reads it: at the start or after whitespace, with a version.
 */
export function isConstructBrowser(userAgent: string | null | undefined): boolean {
  if (!userAgent) return false;
  return userAgent
    .split(/\s+/)
    .some((token) => token.startsWith(CONSTRUCT_PRODUCT) && token.length > CONSTRUCT_PRODUCT.length);
}

/**
 * Whether the backend would refuse this browser an IDE: the check is on and
 * the browser is not Construct Browser. Arguments default to this
 * deployment and this browser.
 */
export function ideRefusedHere(
  required: boolean = env.ideRequiresConstruct,
  userAgent: string | undefined = typeof navigator !== 'undefined' ? navigator.userAgent : undefined
): boolean {
  return required && !isConstructBrowser(userAgent);
}
