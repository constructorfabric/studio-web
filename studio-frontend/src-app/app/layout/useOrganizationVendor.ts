/**
 * Whether the organization in scope is a vendor, for the tabs only a vendor
 * has (`presentation.vendorOnly`, ADR-0073 Amendment 4): a vendor shares any
 * of its projects' code with companies (Vendor code's Shared with), whatever
 * the project's type and whichever kits the project has. A platform
 * administrator marks it, in Admin › Organizations, which invalidates this
 * read (mfe-shared `invalidateOrganizationVendor`, the same cache key).
 */
import { useEffect, useMemo, useRef, useState } from 'react';
import { apiRegistry, useApiQuery, useAppSelector } from '@gears-frontx/react';
import { errorMessage, organizationVendor } from '@constructor-studio/mfe-shared';
import { InstalledKitsApiService } from '@/app/api/InstalledKitsApiService';
import { APP_CONTEXT_SLICE_KEY, type AppContextState } from '@/app/slices/appContextSlice';
import type { StudioScreenExtension } from '@/app/mfe/screenLevels';

/** How many times a failed read of the flag is tried again before the tab stays hidden. */
export const VENDOR_READ_RETRIES = 2;

/** Whether `screen` is one only a vendor's projects have. */
export const isVendorOnly = (screen: StudioScreenExtension): boolean => screen.presentation.vendorOnly === true;

/**
 * Whether `screen` shows for an organization that is (`vendor`) or is not a
 * vendor, where `running` are the kits the deployment runs: always, unless
 * it is for vendors only; then only for a vendor, and only where the
 * deployment runs its kit. Not while either is unknown (`undefined`, `null`).
 */
export function vendorFits(
  screen: StudioScreenExtension,
  vendor: boolean | undefined,
  running: ReadonlySet<string> | null = null
): boolean {
  if (!isVendorOnly(screen)) return true;
  if (vendor !== true) return false;
  const kit = screen.presentation.kit;
  return !kit || (running !== null && running.has(kit));
}

/**
 * Whether the organization in scope is a vendor: `undefined` while unknown,
 * with none in scope, or while not `enabled` (no vendor-only screen on the
 * level: no request). A failed read is tried again {@link VENDOR_READ_RETRIES}
 * times, then logged and answered `false`: the vendor's tab stays hidden
 * rather than showing a tab whose writes the gear may refuse.
 */
export function useOrganizationVendor(enabled = true): boolean | undefined {
  const orgId = useAppSelector(
    (state) => (state[APP_CONTEXT_SLICE_KEY] as AppContextState | undefined)?.org?.id ?? null
  );
  const read = useApiQuery(organizationVendor(orgId ?? ''), { enabled: enabled && !!orgId });
  // Failed reads of this organization's flag: tried again, then given up.
  const attempts = useRef<{ org: string | null; retried: number }>({ org: null, retried: 0 });
  const [gaveUp, setGaveUp] = useState<string | null>(null);
  const failed = read.isError && !read.isFetching;
  // The latest read, for the effect below: it runs once per failure, not per render.
  const latest = useRef(read);
  useEffect(() => {
    latest.current = read;
  });
  useEffect(() => {
    if (!failed || !orgId) return;
    if (attempts.current.org !== orgId) attempts.current = { org: orgId, retried: 0 };
    if (attempts.current.retried < VENDOR_READ_RETRIES) {
      attempts.current.retried += 1;
      void latest.current.refetch();
      return;
    }
    console.warn(
      '[vendor] could not read whether the organization is a vendor; its vendor-only tabs stay hidden:',
      errorMessage(latest.current.error)
    );
    void Promise.resolve().then(() => setGaveUp(orgId));
  }, [failed, orgId]);
  if (!orgId || !enabled) return undefined;
  if (read.isError) return gaveUp === orgId ? false : undefined;
  return read.data?.vendor;
}

/**
 * The kits this deployment runs (ADR-0079 §5), as slugs; `null` while
 * unknown or not `enabled`. A vendor's tab needs its kit running here, not
 * installed in the project.
 */
export function useKitsRunningHere(enabled: boolean): ReadonlySet<string> | null {
  const read = useApiQuery(apiRegistry.getService(InstalledKitsApiService).catalog, { enabled });
  const items = read.data?.items;
  return useMemo(
    () => (items ? new Set(items.filter((k) => k.available_in_deployment).map((k) => k.slug)) : null),
    [items]
  );
}
