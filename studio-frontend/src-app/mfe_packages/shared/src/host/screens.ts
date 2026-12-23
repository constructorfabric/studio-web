/**
 * Which screens a micro-frontend may send the person to (ADR-0068 §5): the
 * shell publishes the routes that show where the person is — its own, and a
 * kit's only where that kit is installed — so a row's button never leads to a
 * tab that is not there. A screen hides such a button instead of offering a
 * dead one.
 *
 * Unknown never hides anything, as in the shell's tabs: outside the shell, or
 * before it knows, every route counts as available; while the installed kits
 * are unknown, every kit does.
 *
 * Declare `STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE` in the entry's
 * `requiredProperties` to read it.
 */

import { useMemo } from 'react';
import { useSharedProperty, type ChildMfeBridge } from '@gears-frontx/react';
import { STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE } from './hostProperties';

export interface AvailableScreens {
  /** The routes of the screens that show where the person is. */
  routes: string[];
  /** The kits installed where the person is, or `null` while unknown. */
  kits: string[] | null;
  /**
   * Every registered screen that is a tab on a level's bar, installed or not,
   * in each level's order (#1099): what a kit's page draws the shell's tabs
   * from. Absent from a shell that predates it.
   */
  tabs?: ShellTab[];
  /**
   * The domain types, by GTS id (`gts.cf.studio.domain.pull_request.v1~`),
   * that a registered screen declares in `needs` or `sectionNeeds` and that
   * are installed where the person is (ADR-0071 §5); `null` while unknown.
   * Absent from a shell that predates it, which counts as unknown.
   */
  types?: string[] | null;
  /**
   * Routes that show but that this browser may not open, by why
   * (`ScreenRefusal`): the IDE where the deployment opens it only in
   * Construct Browser and this is another browser. A screen shows such a
   * button disabled, with the reason, instead of one that fails after the
   * click. Absent: nothing is refused.
   */
  refused?: Record<string, ScreenRefusal>;
}

/**
 * Why a route that shows may not be opened from here:
 * `construct_browser` — the deployment opens it only in Construct Browser
 * (the backend's `DEVICE_NOT_TRUSTED`, `studio_session/device.rs`).
 */
export type ScreenRefusal = 'construct_browser';

/**
 * The browser a screen asks for (`presentation.requiresBrowser`), by the
 * refusal the shell gives where it is not this one: `construct`, a screen
 * that opens an editor session, which the deployment may open only in
 * Construct Browser. The kit that brings the screen says so in its manifest,
 * so the shell names no kit's route.
 */
export const REQUIRED_BROWSERS = { construct: 'construct_browser' } as const satisfies Record<string, ScreenRefusal>;

/**
 * The name the project tab that holds the editor claims (`presentation.holds`):
 * the Overview's Open IDE finds it by this, so the core names no kit's tab.
 */
export const EDITOR_TAB = 'editor';

/**
 * The moments a project frame brings the person to a tab, which a kit claims
 * for its tab in its manifest (`presentation.landing`) and the shell publishes
 * (`ShellTab.landing`). The one list: the shell keeps only these, and the
 * leveled screen's schema lists the same (`screenLevels.test.ts` holds them
 * in step).
 */
export const SCREEN_LANDINGS = ['first-import', 'uploads', 'source'] as const;

/** One of `SCREEN_LANDINGS`. */
export type LandingMoment = (typeof SCREEN_LANDINGS)[number];

/** One registered screen as a level's tab bar lists it (`AvailableScreens.tabs`). */
export interface ShellTab {
  /** `platform`, `organization`, `workspace`, `project` or `admin`. */
  level: string;
  route: string;
  label: string;
  /** The manifest's icon (`lucide:<name>`), or null. */
  icon: string | null;
  /** `main` tabs first, then `settings` ones, each by `order`. */
  placement: 'main' | 'settings';
  order: number;
  /** The kit that brings it; null for the shell's own. */
  kit: string | null;
  /** The name the Studio domain model and `hidden_tabs` know the tab by. */
  modelTab: string;
  /** The extension's entry: which micro-frontend draws it. */
  entry: string;
  /**
   * The moments a project frame brings the person to this tab, as its kit
   * claims them (`presentation.landing`): `first-import`, where a project's
   * first import lands; `uploads`, where its uploaded documents are listed;
   * `source`, where what came out of one of its sources is shown, the source
   * handed over with `handOffSource`.
   * Absent when it claims none, and from a shell that predates it.
   */
  landing?: LandingMoment[];
  /**
   * Names a project's status gives what this tab holds beyond its own name
   * (`modelTab`, else its route's last segment), as its kit claims them
   * (`presentation.holds`): `projectTabRoute` reads them. Absent when it
   * claims none, and from a shell that predates it.
   */
  holds?: string[];
}

function isShellTab(value: unknown): value is ShellTab {
  if (typeof value !== 'object' || value === null) return false;
  const v = value as Partial<ShellTab>;
  return (
    typeof v.level === 'string' &&
    typeof v.route === 'string' &&
    typeof v.label === 'string' &&
    typeof v.entry === 'string' &&
    typeof v.modelTab === 'string' &&
    (v.holds === undefined || (Array.isArray(v.holds) && v.holds.every((name) => typeof name === 'string')))
  );
}

/** The registered tabs the shell publishes, or `null` before it does (or from a shell that does not). */
export function shellTabsOf(value: unknown): ShellTab[] | null {
  if (!isAvailableScreens(value) || !Array.isArray(value.tabs)) return null;
  return value.tabs.filter(isShellTab);
}

export function isAvailableScreens(value: unknown): value is AvailableScreens {
  if (typeof value !== 'object' || value === null) return false;
  const v = value as Partial<AvailableScreens>;
  return (
    Array.isArray(v.routes) &&
    v.routes.every((r) => typeof r === 'string') &&
    (v.kits === null || (Array.isArray(v.kits) && v.kits.every((k) => typeof k === 'string'))) &&
    (v.types === undefined ||
      v.types === null ||
      (Array.isArray(v.types) && v.types.every((k) => typeof k === 'string'))) &&
    (v.refused === undefined ||
      (typeof v.refused === 'object' &&
        v.refused !== null &&
        Object.values(v.refused).every((r) => typeof r === 'string')))
  );
}

const lastSegment = (route: string): string | undefined => route.split('/').filter(Boolean).pop();

/**
 * The route of the project tab a project's status names (ADR-0079): the `tab`
 * of a stage, or the tab (`target`) of a step or signal, and for a step or
 * signal its id or key. A tab answers a name its kit claims for it
 * (`presentation.holds`), else its name in the model (`modelTab`), else its
 * route's last segment, so the frame and the path strip name no kit's tab:
 * `specs`, `model` and `components` are the tabs whose model names they are.
 * A key a tab claims wins over the tab the status names: findings open on
 * the tab that claims `findings`. Null when no project tab answers, or before
 * the shell has published its tabs.
 *
 * A kit bundle built before tabs claimed names (SDK 0.1.x) claims none. The
 * shell reads an editor's tab of that age, whose frame names the frame
 * property's old id, as holding its kit's slug (`withLegacyEditorClaims`),
 * and infers nothing else: such a tab's other names answer once it is
 * rebuilt (docs/kits-in-their-own-repository.md §6).
 */
export function projectTabRoute(
  tabs: readonly ShellTab[] | null,
  name: string | null | undefined,
  key?: string | null
): string | null {
  if (!tabs) return null;
  const project = tabs.filter((tab) => tab.level === 'project');
  const claiming = (word: string) => project.find((tab) => tab.holds?.includes(word));
  const claimed = key ? claiming(key) : undefined;
  if (claimed) return claimed.route;
  if (!name) return null;
  const tab =
    claiming(name) ??
    project.find((candidate) => candidate.modelTab === name) ??
    project.find((candidate) => lastSegment(candidate.route) === name);
  return tab?.route ?? null;
}

/**
 * The route of the tab on `level` whose kit claims to hold `name`
 * (`presentation.holds`), or null: none claims it, or the tabs are not
 * published yet. A screen opens what a record names on the tab that claims
 * it (a run's environment where the environment's kit shows it), so it
 * names no kit's route. Whether it may be opened is `routeAvailable`'s
 * question.
 */
export function claimedTabRoute(tabs: readonly ShellTab[] | null, level: string, name: string): string | null {
  return tabs?.find((tab) => tab.level === level && tab.holds?.includes(name))?.route ?? null;
}

/** Why `route` may not be opened from here, or null: unknown refuses nothing. */
export function routeRefusal(available: AvailableScreens | null, route: string | null | undefined): ScreenRefusal | null {
  if (!route || !available?.refused) return null;
  return Object.prototype.hasOwnProperty.call(available.refused, route) ? available.refused[route] : null;
}

/** Whether `route` may be opened: unknown counts as yes. */
export function routeAvailable(available: AvailableScreens | null, route: string | null | undefined): boolean {
  if (!route) return false;
  return available === null || available.routes.includes(route);
}

/** Whether the kit `slug` is installed where the person is: unknown counts as yes. */
export function kitAvailable(available: AvailableScreens | null, slug: string | null | undefined): boolean {
  if (!slug) return true;
  // A retired slug (ADR-0071 §8) is in `kits` already: the installer lists it in `effective`
  // where everything it resolves to applies, so the portal keeps no alias table of its own.
  return available === null || available.kits === null || available.kits.includes(slug);
}

/**
 * Whether the domain type `gts` (a GTS id, as `needs` names it) is installed
 * where the person is: unknown counts as yes, so nothing hides before the
 * shell knows.
 */
export function typeAvailable(available: AvailableScreens | null, gts: string | null | undefined): boolean {
  if (!gts) return true;
  return available === null || available.types == null || available.types.includes(gts);
}

export interface ScreenAvailability {
  /** Whether a screen at this route may be opened now. */
  route: (route: string | null | undefined) => boolean;
  /** Whether this kit is installed where the person is. */
  kit: (slug: string | null | undefined) => boolean;
  /**
   * Whether this domain type (GTS id) is installed where the person is: for a
   * section a screen shows only with another kit's type (`sectionNeeds`).
   */
  type: (gts: string | null | undefined) => boolean;
  /**
   * Why a screen at this route, though it shows, may not be opened from this
   * browser (`AvailableScreens.refused`), or null.
   */
  refusal: (route: string | null | undefined) => ScreenRefusal | null;
  /**
   * The route of the project tab a project's status names, by its tab and,
   * for a step or signal, its id or key (`projectTabRoute`); null where none
   * answers or the tabs are not known yet. Whether it may be opened is
   * `route`'s question.
   */
  projectTab: (name: string | null | undefined, key?: string | null) => string | null;
  /**
   * The route of the tab on `level` whose kit claims to hold `name`
   * (`claimedTabRoute`); null where none does or the tabs are not known yet.
   * Whether it may be opened is `route`'s question.
   */
  claimedTab: (level: string, name: string) => string | null;
}

/** The shell's answer, as two questions a screen asks before drawing a button. */
export function useScreenAvailability(options?: { bridge?: ChildMfeBridge }): ScreenAvailability {
  const value = useSharedProperty<unknown>(STUDIO_SHARED_PROPERTY_SCREENS_AVAILABLE, options);
  // By content: the bridge hands a new object on every publish.
  const key = isAvailableScreens(value)
    ? JSON.stringify({
        routes: value.routes,
        kits: value.kits,
        types: value.types ?? null,
        refused: value.refused,
        // What a tab is found by: the rest of a tab does not change an answer here.
        tabs: shellTabsOf(value)?.map(({ level, route, modelTab, holds }) => ({ level, route, modelTab, holds })) ?? null,
      })
    : '';
  return useMemo(() => {
    const available = key ? (JSON.parse(key) as AvailableScreens & { tabs: ShellTab[] | null }) : null;
    const tabs = available?.tabs ?? null;
    return {
      route: (route) => routeAvailable(available, route),
      kit: (slug) => kitAvailable(available, slug),
      type: (gts) => typeAvailable(available, gts),
      refusal: (route) => routeRefusal(available, route),
      projectTab: (name, key) => projectTabRoute(tabs, name, key),
      claimedTab: (level, name) => claimedTabRoute(tabs, level, name),
    };
  }, [key]);
}
