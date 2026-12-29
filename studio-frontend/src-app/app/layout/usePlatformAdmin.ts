/**
 * The platform administrator, as the shell shows its levels by. One fact,
 * decided once by `contextCatalogs` with the backend's rule (homed in the
 * platform root, or an active membership of it) and kept in the context
 * slice: every menu, the sidebar, the path bar, the level tabs and the
 * address (`materialize`) read it here, so they cannot disagree.
 *
 * The platform and Admin levels are the platform administrator's only. An
 * organization's owner finds what of Admin was about their organization on
 * the organization level: Members, Access, Secrets, Studio domain model,
 * Objects and Views under `/manage/…` (out of the tabs, led to from Settings),
 * Connections as its tab.
 */
import { useAppSelector } from '@gears-frontx/react';
import { resolveLevelMenu, type ScreenLevel, type StudioScreenExtension } from '@/app/mfe/screenLevels';
import { APP_CONTEXT_SLICE_KEY, type AppContextState } from '@/app/slices/appContextSlice';

/** The levels above the organization: only the platform administrator's. */
export function isPlatformAdminLevel(level: ScreenLevel | string): boolean {
  return level === 'platform' || level === 'admin';
}

/** Whether the signed-in person is the platform administrator; false until the context resolved. */
export function usePlatformAdmin(): boolean {
  return useAppSelector((state) => {
    const context = state[APP_CONTEXT_SLICE_KEY] as AppContextState | undefined;
    // `platform` access is the administrator with no organization yet.
    return context?.platformAdmin === true || context?.access === 'platform';
  });
}

/** Which of the platform and Admin levels the menus offer: the platform administrator's, when a screen is there. */
export function offeredAdminLevels(
  screens: readonly StudioScreenExtension[],
  platformAdmin: boolean
): { platform: boolean; admin: boolean } {
  if (!platformAdmin) return { platform: false, admin: false };
  return {
    platform: resolveLevelMenu(screens, 'platform').length > 0,
    admin: resolveLevelMenu(screens, 'admin').length > 0,
  };
}

/** {@link offeredAdminLevels} for the signed-in person. */
export function useAdminLevels(screens: readonly StudioScreenExtension[]): { platform: boolean; admin: boolean } {
  return offeredAdminLevels(screens, usePlatformAdmin());
}

/**
 * Whether the signed-in person may administer organization `orgId`: what the
 * sidebar shows Organization settings by, and the bar over the screen its
 * scope badge. The backend's answer (`may_administer` on `/me/memberships`,
 * the rule the organization's administration screens are guarded by: its
 * owner, an administrator on the roles model, a platform administrator);
 * the platform administrator administers every organization by that rule.
 * False until the context resolved, so the group never flashes.
 */
export function useMayAdministerOrganization(orgId: string | null | undefined): boolean {
  const platformAdmin = usePlatformAdmin();
  const administered = useAppSelector((state) => {
    const context = state[APP_CONTEXT_SLICE_KEY] as AppContextState | undefined;
    return !!orgId && (context?.administeredOrgs ?? []).includes(orgId);
  });
  return !!orgId && (platformAdmin || administered);
}
