/**
 * Where the project frame brings the person at a moment of its own, without
 * naming a kit's tab: the project tab whose kit claims the moment in its
 * manifest (`presentation.landing`), as the shell publishes the tabs
 * (`AvailableScreens.tabs`, read with `shellTabsOf`). Only a tab that shows
 * where the person is counts, so with its kit off there is none, and the frame
 * stays where it is.
 */

import { isAvailableScreens, routeAvailable, shellTabsOf, type LandingMoment } from '@constructor-studio/mfe-shared';

/**
 * `first-import`: a project's first import has started, and its rows arrive
 * on the tab that claims it. `uploads`: the project's uploaded documents, as
 * Sources counts them, are listed on the tab that claims it. `source`: what
 * came out of one source, handed over with `handOffSource`, is shown on the
 * tab that claims it. The list is
 * mfe-shared's (`SCREEN_LANDINGS`).
 */
export type { LandingMoment };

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
