/**
 * Screen levels
 *
 * Constructor Studio has five levels (ADR-0069): the platform above every
 * organization, the organization, a workspace, a project, and Admin — the
 * administration beside them. The tabs show the items of the level in scope
 * and nothing else. This module
 * is the whole of what the shell knows about that: how a screen extension
 * declares its level, and how the items of one level are ordered.
 */

// @cpt-dod:cpt-studiofrontend-dod-shell-levels-declared:p1
import type { ExtensionPresentation, ScreenExtension } from '@gears-frontx/react';
import type { ArtifactAddress } from '@constructor-studio/shell-sdk/ports';
import { SCREEN_LANDINGS, type LandingMoment } from '@constructor-studio/mfe-shared';

export const SCREEN_LEVELS = ['platform', 'organization', 'workspace', 'project', 'admin'] as const;

export type ScreenLevel = (typeof SCREEN_LEVELS)[number];

/**
 * A level whose screens carry no workspace and no project: the platform, the
 * organization and Admin. Below it the address names a workspace, and a
 * project under it.
 */
export function isAboveWorkspace(level: ScreenLevel | undefined): boolean {
  return level === 'platform' || level === 'organization' || level === 'admin';
}

/** The order of a screen that declares none: after every screen that does. */
export const UNDECLARED_ORDER = 999;

// 'hidden' is registered and mountable but never listed: a screen reached by
// something other than the tabs, such as opening an artifact.
// 'product' is listed in the product menu on the wordmark, never in the tabs.
export type ScreenPlacement = 'main' | 'settings' | 'hidden' | 'product';

export interface LeveledPresentation {
  level?: string;
  /** The tab works but its place is not settled: drawn with an EXP mark. */
  experimental?: boolean;
  /** The kit that brings the screen; shown only where the kit is installed. */
  kit?: string;
  /**
   * The domain types the screen shows that another kit brings (ADR-0070 §2),
   * by GTS id (`gts.cf.studio.domain.<type>.v1~`, ADR-0071 §5): shown only
   * where every one is installed.
   */
  needs?: readonly string[];
  /**
   * Domain types (GTS ids) a section inside the screen shows that another kit
   * brings: the screen always shows; the shell publishes whether each is
   * installed (screens available, `types`) and the screen hides the section.
   */
  sectionNeeds?: readonly string[];
  /**
   * The project types (GTS ids, `project.config` `project_type_id`) a
   * project-level tab is for: a kit may declare several (ADR-0073 Amendment
   * 3), and a tab of one is shown only in a project of it. Absent: every
   * project the kit applies to.
   */
  projectTypes?: readonly string[];
  /**
   * Shown only where the organization in scope is a vendor (ADR-0073
   * Amendment 4): a vendor shares any of its projects' code with companies
   * (Vendor code's Shared with). Not while that is unknown.
   */
  vendorOnly?: boolean;
  placement?: string;
  section?: string;
  parentSection?: string;
  /**
   * `section` is a prefix: the screen answers every section that starts with
   * it (`type:` answers `type:reports`). How a generic screen takes the tabs
   * the Studio domain model adds (ADR-0066), whose names no manifest knows.
   */
  sectionPrefix?: boolean;
  /**
   * The name of the `shows` relation on the level's type in the Studio domain
   * model that this tab is (the prototype's tab id: `org` for the
   * organization's Overview). Absent: the section, else the route's last
   * segment. A relation of that name is this tab, not a generic one, and a
   * level's `hidden_tabs` names the tab by it.
   */
  modelTab?: string;
  /**
   * Who the screen is for: `platform-admin` is offered only to a platform
   * administrator (Admin › System, whose reads refuse anybody else, #1044).
   * Absent: everybody the level is offered to. Not an authority: the gears
   * behind the screen refuse for themselves.
   */
  audience?: string;
  /**
   * An organization-level screen of the organization's own administration
   * (its members, access, secrets, connections, settings): the sidebar lists
   * it under Organization settings, apart from the platform's administration
   * (the `admin` level, platform administrators only), and the bar over the
   * screen names the organization as its scope. Listed there even when its
   * placement keeps it out of the tabs (`hidden`).
   */
  administration?: boolean;
  /**
   * An organization tab the sidebar raises to its top list, beside Projects
   * (the components kit's catalogue): the kit asks for it in its manifest, so
   * the shell names no kit's screen.
   */
  sidebar?: boolean;
  /**
   * The moments a project frame brings the person to this tab, by name
   * (mfe-shared `SCREEN_LANDINGS`): `first-import`, when a project's first import
   * starts, where its rows arrive; `uploads`, from the project's uploaded
   * documents, where they are listed; `source`, from one of the project's
   * sources, where what came out of it is shown. The kit that brings the tab claims them
   * in its manifest, so the frame names no kit's tab; the shell publishes
   * them in the screens-available property (`tabs[].landing`).
   */
  landing?: readonly string[];
  /**
   * The label in the other languages, by language code (`{ ru, ar }`): a
   * kit's screen brings its own words, so the shell's dictionary names no
   * kit's screen (`useScreenLabel`).
   */
  labels?: Readonly<Record<string, string>>;
  /**
   * Names a project's status gives what this tab holds beyond the tab's own
   * (`modelTab`, else its route's last segment): a tab the status names by
   * another word, or a step or signal whose evidence is here rather than on
   * the tab the status names; or, on any level, what a record a core screen
   * shows names that this tab shows (a run's `environment`). The kit that
   * brings the tab claims them in its
   * manifest, so the project frame and the path strip name no kit's tab; the
   * shell publishes them in the screens-available property (`tabs[].holds`).
   */
  holds?: readonly string[];
  /**
   * The artifact kinds this screen opens, and how its editor frame addresses
   * each (`ArtifactAddress`). The screen that declares it is where an
   * artifact opens: the kit that brings the editor says so in its manifest,
   * so the shell names neither its screen nor the kinds (ADR-0079).
   */
  opens?: Readonly<Record<string, string>>;
  /**
   * The browser the screen asks for: `construct`, a screen that opens an
   * editor session, which the deployment may open only in Construct Browser
   * (the backend's `DEVICE_NOT_TRUSTED`). Where it does and this is another
   * browser, the shell publishes the screen's route as refused
   * (`refused[route]`, `construct_browser`); the kit says so in its
   * manifest, so the shell names no kit's route.
   */
  requiresBrowser?: 'construct';
}

/**
 * How the editor's frame is told about an artifact it opens: `path`, a file
 * in one of the project's checkouts; `workspace`, an item by its id in the
 * workspace the project reads it from. The shell SDK's, which a kit's
 * `editor.connect` reads too.
 */
export type { ArtifactAddress };

const ARTIFACT_ADDRESSES: ReadonlySet<string> = new Set<ArtifactAddress>(['path', 'workspace']);

/** The kinds a screen opens (`presentation.opens`), each with how it is addressed; empty for most screens. */
export function opensOf(extension: StudioScreenExtension): ReadonlyMap<string, ArtifactAddress> {
  const declared: unknown = extension.presentation.opens;
  const out = new Map<string, ArtifactAddress>();
  if (typeof declared !== 'object' || declared === null || Array.isArray(declared)) return out;
  for (const [kind, address] of Object.entries(declared)) {
    if (typeof address === 'string' && ARTIFACT_ADDRESSES.has(address)) out.set(kind, address as ArtifactAddress);
  }
  return out;
}

/** The moments `extension` claims (`presentation.landing`), known ones only (mfe-shared `SCREEN_LANDINGS`); empty for most screens. */
export function landingOf(extension: StudioScreenExtension): LandingMoment[] {
  const declared: unknown = extension.presentation.landing;
  if (!Array.isArray(declared)) return [];
  return declared.filter((moment): moment is LandingMoment => (SCREEN_LANDINGS as readonly unknown[]).includes(moment));
}

/** The names `extension` claims to hold (`presentation.holds`), well-formed ones only; empty for most screens. */
export function holdsOf(extension: StudioScreenExtension): string[] {
  const declared: unknown = extension.presentation.holds;
  if (!Array.isArray(declared)) return [];
  return declared.filter((name): name is string => typeof name === 'string' && /^[a-z0-9_-]+$/.test(name));
}

/** The audience a platform administrator's screen declares. */
export const PLATFORM_ADMIN_AUDIENCE = 'platform-admin';

/** Whether `extension` is offered to this person, by its `audience`. */
export function offeredTo(extension: StudioScreenExtension, platformAdmin: boolean): boolean {
  return extension.presentation.audience !== PLATFORM_ADMIN_AUDIENCE || platformAdmin;
}

/**
 * A level whose screens are the platform's, not an organization's: the
 * platform and Admin (platform administration). Their address carries no
 * organization, and the bar over the screen calls their scope Platform.
 */
export function isPlatformScope(level: ScreenLevel | string | undefined): boolean {
  return level === 'platform' || level === 'admin';
}

/** Whether `extension` is one of the organization's administration screens (`presentation.administration`). */
export function isOrganizationAdministration(extension: StudioScreenExtension | undefined): boolean {
  return !!extension && levelOf(extension) === 'organization' && extension.presentation.administration === true;
}

/**
 * The organization's administration screens, in their declared order: the
 * organization-level screens that say so (`presentation.administration`),
 * hidden ones included, offered to this person by their audience.
 */
export function organizationAdministration(
  extensions: readonly StudioScreenExtension[],
  platformAdmin: boolean
): StudioScreenExtension[] {
  return extensions
    .filter((extension) => isOrganizationAdministration(extension) && offeredTo(extension, platformAdmin))
    .sort((a, b) => (a.presentation.order ?? UNDECLARED_ORDER) - (b.presentation.order ?? UNDECLARED_ORDER));
}

/** Whether `extension` answers `section`: its own, or one under its prefix. */
export function answersSection(extension: StudioScreenExtension, section: string): boolean {
  const own = sectionOf(extension);
  if (own === undefined) return false;
  if (section === own) return true;
  return extension.presentation.sectionPrefix === true && section.length > own.length && section.startsWith(own);
}

/**
 * A screen extension as Studio declares it: `route` stays in `presentation`
 * (ADR-0028), where mfes 0.4 moved it out to the extension itself.
 */
export type StudioScreenExtension = Omit<ScreenExtension, 'route' | 'presentation'> & {
  presentation: ExtensionPresentation & { route: string } & LeveledPresentation;
};

const DEFAULT_LEVEL: ScreenLevel = 'organization';

function isScreenLevel(value: unknown): value is ScreenLevel {
  return typeof value === 'string' && (SCREEN_LEVELS as readonly string[]).includes(value);
}

// @cpt-begin:cpt-studiofrontend-algo-shell-levels-menu:p1:inst-2
// @cpt-begin:cpt-studiofrontend-algo-shell-levels-menu:p1:inst-3
export function levelOf(extension: StudioScreenExtension): ScreenLevel {
  const declared = extension.presentation.level;
  return isScreenLevel(declared) ? declared : DEFAULT_LEVEL;
}
// @cpt-end:cpt-studiofrontend-algo-shell-levels-menu:p1:inst-3
// @cpt-end:cpt-studiofrontend-algo-shell-levels-menu:p1:inst-2

// The MFE's own token for this item, when the item is a section of a screen.
export function sectionOf(extension: StudioScreenExtension): string | undefined {
  return extension.presentation.section;
}

// For a hidden screen: the section whose tab stays active while it is mounted.
export function parentSectionOf(extension: StudioScreenExtension): string | undefined {
  return extension.presentation.parentSection;
}

export function placementOf(extension: StudioScreenExtension): ScreenPlacement {
  const declared = extension.presentation.placement;
  return declared === 'settings' || declared === 'hidden' || declared === 'product' ? declared : 'main';
}

// @cpt-dod:cpt-studiofrontend-dod-shell-levels-entry-point:p1
export function entryPointOf(
  extensions: readonly StudioScreenExtension[],
  level: ScreenLevel,
): StudioScreenExtension | undefined {
  return resolveLevelMenu(extensions, level)[0];
}

export function resolveLevelMenu(
  extensions: readonly StudioScreenExtension[],
  level: ScreenLevel,
): StudioScreenExtension[] {
  // @cpt-begin:cpt-studiofrontend-algo-shell-levels-menu:p1:inst-1
  const ofLevel = extensions.filter((extension) => levelOf(extension) === level);
  // @cpt-end:cpt-studiofrontend-algo-shell-levels-menu:p1:inst-1

  // @cpt-begin:cpt-studiofrontend-algo-shell-levels-menu:p1:inst-4
  const byOrder = [...ofLevel].sort(
    (a, b) => (a.presentation.order ?? UNDECLARED_ORDER) - (b.presentation.order ?? UNDECLARED_ORDER),
  );
  // @cpt-end:cpt-studiofrontend-algo-shell-levels-menu:p1:inst-4

  // @cpt-begin:cpt-studiofrontend-algo-shell-levels-menu:p1:inst-5
  // @cpt-begin:cpt-studiofrontend-algo-shell-levels-menu:p1:inst-7
  // Hidden items fall out here by being neither main nor settings. That is also
  // what keeps them from being a level's entry point, which is this list's head.
  const main = byOrder.filter((extension) => placementOf(extension) === 'main');
  const settings = byOrder.filter((extension) => placementOf(extension) === 'settings');
  // @cpt-end:cpt-studiofrontend-algo-shell-levels-menu:p1:inst-7
  // @cpt-end:cpt-studiofrontend-algo-shell-levels-menu:p1:inst-5

  // @cpt-begin:cpt-studiofrontend-algo-shell-levels-menu:p1:inst-6
  return [...main, ...settings];
  // @cpt-end:cpt-studiofrontend-algo-shell-levels-menu:p1:inst-6
}
