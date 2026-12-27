/**
 * Where a screen brings the person at a moment of its own, without naming a
 * kit's tab: the project tab whose kit claims the moment in its manifest
 * (`presentation.landing`), as the shell publishes the tabs
 * (`AvailableScreens.tabs`, read with `shellTabsOf`). Only a tab that shows
 * where the person is counts, so with its kit off there is none, and the
 * screen stays where it is.
 *
 * `first-import`: a project's first import has started, and its rows arrive
 * on the tab that claims it. `uploads`: the project's uploaded documents are
 * listed on the tab that claims it. `source`: what came out of one source,
 * handed over with `handOffSource`, is shown on the tab that claims it. The
 * list is `SCREEN_LANDINGS`.
 */

import { useSharedProperty } from '@gears-frontx/react';
import { STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE } from './hostProperties';
import { isAvailableScreens, routeAvailable, shellTabsOf, type LandingMoment } from './screens';

/** The route of the first project tab claiming `moment` that shows here, or null: none claims it, or its kit is off. */
export function landingRoute(published: unknown, moment: LandingMoment): string | null {
  const tabs = shellTabsOf(published);
  if (!tabs) return null;
  const available = isAvailableScreens(published) ? published : null;
  const tab = tabs.find(
    (candidate) =>
      candidate.level === 'project' &&
      Array.isArray(candidate.landing) &&
      candidate.landing.includes(moment) &&
      routeAvailable(available, candidate.route)
  );
  return tab?.route ?? null;
}

/**
 * The route of the project tab a kit claims `moment` for, as the shell
 * publishes the tabs, or null: none claims it, its kit is off, or the shell
 * has not said yet. Open it with `openScreen`.
 */
export function useLandingRoute(moment: LandingMoment): string | null {
  const published = useSharedProperty<unknown>(STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE);
  return landingRoute(published, moment);
}
