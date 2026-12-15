/**
 * Whether an organization is a vendor (ADR-0073 Amendment 4), read through
 * the gateway so every reader shares one cache entry: the shell's tabs (a
 * `presentation.vendorOnly` screen, Vendor code's Shared with, shows only in
 * a vendor's projects) and Admin › Organizations. Admin invalidates it after
 * a platform administrator changes the flag, so the shell's tabs follow
 * without a reload.
 */

import type { EndpointDescriptor } from '@gears-frontx/react';
import { gateway, invalidateGateway, withQuery, type InvalidatingCache } from './gateway';

/** `GET /studio-organizations/v1/vendor?organization_id=<org>`. */
export function organizationVendorPath(orgId: string): string {
  return withQuery('/studio-organizations/v1/vendor', { organization_id: orgId });
}

/** The flag's read: one descriptor, so one cache entry, for every reader. */
export function organizationVendor(orgId: string): EndpointDescriptor<{ vendor: boolean }> {
  return gateway().get<{ vendor: boolean }>(organizationVendorPath(orgId));
}

/** Marks `orgId`'s flag stale: the shell's tabs and Admin read it again. */
export function invalidateOrganizationVendor(cache: InvalidatingCache, orgId: string): void {
  invalidateGateway(cache, organizationVendorPath(orgId));
}
