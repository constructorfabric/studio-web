import { useSharedProperty } from '@gears-frontx/react';
import { STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE } from '@constructor-studio/mfe-shared';
import { landingRoute, type LandingMoment } from '../model/landing';

/**
 * The route of the project tab a kit claims `moment` for, as the shell
 * publishes the tabs, or null: none claims it, its kit is off, or the shell
 * has not said yet. The frame opens it with `openScreen` and names no kit's tab.
 */
export function useLandingRoute(moment: LandingMoment): string | null {
  const published = useSharedProperty<unknown>(STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE);
  return landingRoute(published, moment);
}
