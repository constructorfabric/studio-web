/**
 * Tells the micro-frontends which screens they may send the person to
 * (`…context.screens.available.v1~`): the registered screens that show where
 * the person is — the shell's own, and a kit's only where its kit is installed
 * (`screenShows`, the tabs' own rule) — and the installed kits. A row on an
 * Overview or in the Inbox reads it (mfe-shared `useScreenAvailability`) and
 * offers no button to a tab that is not there.
 *
 * It also lists every registered tab of every level, installed or not
 * (`tabs`), so a kit's page can draw a level's bar with the kit's tabs among
 * the shell's (#1099) and the project frame can find the tab a kit claims a
 * moment for (`landing`), and the IDE as refused (`refused`) where the
 * deployment opens it only in Construct Browser and this is another browser.
 *
 * Renders nothing; mounted once by the Layout.
 */

import { useEffect } from 'react';
import { useDomainExtensions, useFrontX, FRONTX_SCREEN_DOMAIN } from '@gears-frontx/react';
import { REQUIRED_BROWSERS, type AvailableScreens as Available, type ScreenRefusal, type ShellTab } from '@constructor-studio/mfe-shared';
import {
  holdsOf,
  landingOf,
  levelOf,
  placementOf,
  SCREEN_LEVELS,
  UNDECLARED_ORDER,
  type StudioScreenExtension,
} from '@/app/mfe/screenLevels';
import { publishAvailableScreens } from '@/app/mfe/sharedContext';
import { ideRefusedHere } from '@/app/config/constructBrowser';
import { modelNameOf } from './modelTabs';
import { screenShows, sectionTypesNeeded, typesNeeded, useInstalledKits, useInstalledTypes } from './useInstalledKits';
import { useDomainModelInvalidation } from './useModelTabs';

/** Every registered screen that is a tab on a level's bar, each level's main tabs then its settings, by order. */
export function shellTabs(screens: readonly StudioScreenExtension[]): ShellTab[] {
  const tabs: ShellTab[] = [];
  for (const screen of screens) {
    const placement = placementOf(screen);
    const route = screen.presentation?.route;
    if ((placement !== 'main' && placement !== 'settings') || !route) continue;
    const icon = screen.presentation.icon;
    const landing = landingOf(screen);
    const holds = holdsOf(screen);
    tabs.push({
      level: levelOf(screen),
      route,
      label: String(screen.presentation.label ?? route),
      icon: typeof icon === 'string' ? icon : null,
      placement,
      order: screen.presentation.order ?? UNDECLARED_ORDER,
      kit: screen.presentation.kit ?? null,
      modelTab: modelNameOf(screen),
      entry: String(screen.entry),
      // Where a project frame lands, claimed by the kit whose tab it is: absent from most.
      ...(landing.length > 0 ? { landing } : {}),
      // What a project's status names this tab by, beyond its own name: absent from most.
      ...(holds.length > 0 ? { holds } : {}),
    });
  }
  const level = (tab: ShellTab) => (SCREEN_LEVELS as readonly string[]).indexOf(tab.level);
  return tabs.sort(
    (a, b) =>
      level(a) - level(b) ||
      Number(a.placement === 'settings') - Number(b.placement === 'settings') ||
      a.order - b.order ||
      a.route.localeCompare(b.route)
  );
}

/** Every domain type (GTS id) a registered screen declares in `needs` or `sectionNeeds`. */
export function typesDeclared(screens: readonly StudioScreenExtension[]): string[] {
  const out = new Set<string>();
  for (const screen of screens) {
    if (!screen.presentation) continue;
    for (const t of [...typesNeeded(screen), ...sectionTypesNeeded(screen)]) out.add(t);
  }
  return [...out].sort();
}

/**
 * Why a screen may not be opened from this browser, or null: a screen that
 * asks for Construct Browser (`presentation.requiresBrowser`, the kit's word
 * in its manifest) where the deployment opens an editor only there and this
 * is another browser.
 */
export function browserRefusal(screen: StudioScreenExtension, constructRefused: boolean): ScreenRefusal | null {
  const required: unknown = screen.presentation?.requiresBrowser;
  if (required !== 'construct' || !constructRefused) return null;
  return REQUIRED_BROWSERS[required];
}

/**
 * What the shell publishes for these screens, installed kits and installed
 * domain types (`null`: unknown). `types` lists only the declared types
 * (`typesDeclared`) that are installed.
 */
export function availableScreens(
  screens: readonly StudioScreenExtension[],
  installed: ReadonlySet<string> | null,
  types: ReadonlySet<string> | null = null,
  constructRefused = false
): Available {
  const routes = new Set<string>();
  const refused: Record<string, ScreenRefusal> = {};
  for (const screen of screens) {
    const route = screen.presentation?.route;
    if (!route || !screenShows(screen, installed, types)) continue;
    routes.add(route);
    const why = browserRefusal(screen, constructRefused);
    if (why) refused[route] = why;
  }
  return {
    routes: [...routes].sort(),
    kits: installed ? [...installed].sort() : null,
    tabs: shellTabs(screens),
    types: types ? typesDeclared(screens).filter((t) => types.has(t)) : null,
    ...(Object.keys(refused).length > 0 ? { refused } : {}),
  };
}

export const AvailableScreens: React.FC = () => {
  const app = useFrontX();
  const screens = useDomainExtensions(FRONTX_SCREEN_DOMAIN) as StudioScreenExtension[];
  const installed = useInstalledKits();
  // The one place the shell hears that the domain model changed.
  useDomainModelInvalidation();
  // Read only where some screen declares a type it needs (ADR-0071 §5).
  const types = useInstalledTypes(typesDeclared(screens).length > 0);
  // The deployment opens an editor only in Construct Browser and this is another one.
  const value = availableScreens(screens, installed, types, ideRefusedHere());
  // Published by content: a new array of the same screens is not news.
  const tabsKey = (value.tabs ?? [])
    .map(
      (tab) =>
        `${tab.level}:${tab.route}:${tab.label}:${tab.order}:${tab.landing?.join(',') ?? ''}:${tab.holds?.join(',') ?? ''}`
    )
    .join('\n');
  const key = `${value.routes.join('\n')}|${value.kits?.join('\n') ?? '?'}|${value.types?.join('\n') ?? '?'}|${tabsKey}|${JSON.stringify(value.refused ?? {})}`;
  useEffect(() => {
    publishAvailableScreens(app, value);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `value` is read through its key
  }, [app, key]);
  return null;
};

AvailableScreens.displayName = 'AvailableScreens';
