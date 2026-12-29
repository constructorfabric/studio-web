/**
 * The scope an administration screen acts on, for the badge in the bar over
 * it: the platform (the platform and Admin levels, whose address names no
 * organization), or the organization in scope for one of its administration
 * screens (`presentation.administration`). Null for every other screen.
 */
import { isOrganizationAdministration, isPlatformScope, type ScreenLevel, type StudioScreenExtension } from '@/app/mfe/screenLevels';

export type ScreenScope = { kind: 'platform' } | { kind: 'organization'; name: string } | null;

export function screenScopeOf(
  level: ScreenLevel,
  mounted: StudioScreenExtension | undefined,
  organization: { name: string } | null | undefined
): ScreenScope {
  if (isPlatformScope(level)) return { kind: 'platform' };
  if (level === 'organization' && isOrganizationAdministration(mounted) && organization?.name) {
    return { kind: 'organization', name: organization.name };
  }
  return null;
}
