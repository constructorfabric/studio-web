/**
 * Whether the organization in scope is a vendor, for the tabs only a vendor
 * has (`presentation.vendorOnly`, ADR-0073 Amendment 4): a vendor shares any
 * of its projects' code with companies (Vendor code's Shared with). A
 * platform administrator marks it, in Admin › Organizations.
 */
import { apiRegistry, useApiQuery, useAppSelector } from '@gears-frontx/react';
import { OrganizationsApiService } from '@/app/api';
import { APP_CONTEXT_SLICE_KEY, type AppContextState } from '@/app/slices/appContextSlice';
import type { StudioScreenExtension } from '@/app/mfe/screenLevels';

/**
 * Whether `screen` shows for an organization that is (`vendor`) or is not a
 * vendor: always, unless it is for vendors only; then only for one, and not
 * while that is unknown (`undefined`).
 */
export function vendorFits(screen: StudioScreenExtension, vendor: boolean | undefined): boolean {
  return screen.presentation.vendorOnly !== true || vendor === true;
}

/** Whether the organization in scope is a vendor: `undefined` while unknown or with none in scope. */
export function useOrganizationVendor(): boolean | undefined {
  const orgId = useAppSelector(
    (state) => (state[APP_CONTEXT_SLICE_KEY] as AppContextState | undefined)?.org?.id ?? null
  );
  const read = useApiQuery(apiRegistry.getService(OrganizationsApiService).vendor({ orgId: orgId ?? '' }), {
    enabled: !!orgId,
  });
  if (!orgId) return undefined;
  if (read.isError) return false;
  return read.data?.vendor;
}
