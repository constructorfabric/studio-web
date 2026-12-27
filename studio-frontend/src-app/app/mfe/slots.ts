/**
 * Named slots: where a kit contributes into a screen it does not own
 * (ADR-0068 §2 "`section` in a screen", issue #1006).
 *
 * The contract:
 *
 * - **A slot is a domain the shell registers.** One FrontX extension domain
 *   per named slot (`SHELL_SLOTS`), with the concurrent mount strategy: every
 *   contribution gets its own container, side by side. A kit cannot add a
 *   slot (a runtime package declares no domains); it contributes to the ones
 *   the shell has, and a package naming a domain the shell does not have is
 *   refused (`mfe/runtimeKits.ts`).
 * - **A contribution is an extension in that domain**, of the type
 *   `KIT_SLOT_EXTENSION_TYPE` (`schemas/extension_slot_contribution.v1.json`),
 *   whose entry is an ordinary Module Federation entry. Its `presentation`:
 *   `label` (what a failure names), `order` (ascending, then id; undeclared
 *   last), `kit` (shown only where that kit is installed — set by the shell
 *   for a runtime kit), and optionally `level` (only at that level) and
 *   `screen` (only with the screen at that route, e.g. `/projects/overview`).
 *   A built-in kit's contribution with `everyOrganization` shows wherever
 *   the deployment runs its kit, installed here or not: the answer to what
 *   another organization sent this one, such as a vendor's invitation
 *   (ADR-0086 Amendment 4; the kit's `kit.json` names the Inbox source and
 *   the MCP tools that go with it in its `every_organization`). The shell
 *   drops the mark from a kit loaded at run time.
 * - **What a contribution is told**: the slot domains declare the same
 *   shared properties as the overlay domain plus the section and the live
 *   event — theme, language, organization, workspace, project, section,
 *   person, last studio event, the screens available. An entry asking for anything else is refused
 *   at registration.
 * - **Isolation**: each contribution mounts on its own action chain into its
 *   own shadow root; one that fails to load or mount is replaced by a small
 *   note naming it (`layout/KitSlot.tsx`) and put on the runtime kit tile,
 *   and the others are untouched. It is not mounted again until its
 *   registration changes (an upgrade) or it leaves and comes back.
 * - **Lifecycle**: a contribution of a kit that is uninstalled is
 *   unregistered with the rest of the kit, and the runtime releases it; an
 *   upgraded one is mounted again at its new revision.
 *
 * The slots the shell draws:
 *
 * | Slot | Where | Typical contribution |
 * |---|---|---|
 * | `project.header.status` | beside the open project in the path bar | a status chip (ADR-0068 §3's example) |
 * | `screen.toolbar.actions` | the end of the level's tab row | an action button for the level or one screen |
 * | `screen.panels` | above the screen, for the screen it names | a panel on Project › Overview |
 *
 * Overview, Inbox, Workspaces and a workspace's Projects also expose named
 * anchors inside their screen. The host mounts the slot domain into each
 * anchor while keeping ownership of the lifecycle and contribution visibility:
 *
 * | Slot | Where |
 * |---|---|
 * | `organization.overview.content` | Organization › Overview, after its tiles |
 * | `organization.inbox.content` | the Inbox, above its list (a block that answers an item of the list, such as an invitation) |
 * | `organization.workspaces.content` | Organization › Workspaces, above the list (a block about workspaces or projects not in it yet, such as an invitation to answer; it is drawn with no workspace at all, where Projects leads before the first one) |
 * | `workspace.projects.content` | a workspace's Projects, above the project list (a block about projects not in the list yet, such as an invitation to answer) |
 *
 * Project › Overview is laid out like a repository's home page: a wide main
 * column and a narrow sidebar. Where a kit's block goes is the slot its
 * manifest names, so the screen never names a kit:
 *
 * | Slot | Where on Project › Overview |
 * |---|---|
 * | `project.overview.lead` | the main column's top, before "What to do now" (the path) |
 * | `project.overview.content` | the main column, after "What to do now" (cards) |
 * | `project.overview.side` | the sidebar, after About and Repositories (compact sections) |
 *
 * The project frame keeps the project's sources (its config) and lets them be
 * connected; what is known of each, and syncing them, is a kit's. So its
 * sections draw anchors where that shows, each with a plain list of the
 * config's sources where no kit fills it, and name no kit:
 *
 * | Slot | Where |
 * |---|---|
 * | `project.overview.repositories` | Overview's sidebar, after About (the sources, with what a kit knows of them) |
 * | `project.sources.content` | Project › Sources, above the list (a kit's part of the sources, such as its documents' upload) |
 * | `project.sources.list` | Project › Sources' list of the sources |
 * | `project.settings.repositories` | Settings › Repositories' list of the sources |
 * | `project.frame` | every section of the frame, drawing nothing (a kit's watch over the open project, such as its sources' sync) |
 * | `project.files.content` | above a kit tab's list of the project's files (another kit's part of them, such as its documents' upload) |
 *
 * The admin MFE's screens expose anchors at the places a kit's section used
 * to be drawn by the screen itself, so the screen names no kit:
 *
 * | Slot | Where |
 * |---|---|
 * | `admin.profile.connections` | Profile › Your connections, before each organization's (a person's own keys, such as model keys) |
 * | `admin.objects.content` | Objects, below its title (the graph's types and which of them are components) |
 * | `admin.connections.content` | Connections (the organization's, and Admin › Integrations), below the list (what deploys with a connection) |
 * | `admin.git-spaces.content` | Admin › Git spaces, below the installation Git's settings (the runners organizations' CI runs on) |
 *
 * Project › Settings draws one, in its CI and build card, below the
 * organization's CI:
 *
 * | Slot | Where |
 * |---|---|
 * | `project.settings.build` | Project › Settings › CI and build, below the organization's CI (where this project builds, and the way to its build plan) |
 *
 * A placement is a slot of its own rather than a field on the contribution:
 * a slot domain mounts its contributions into one container, so two places
 * on one screen are two domains.
 *
 * A screen whose own list a contribution reads too (Connections, and the
 * clusters a kit says deploy) tells it when that list changed: the anchor's
 * `revision` (mfe-shared `KitContentSlot`) says so with a DOM event that
 * leaves the screen's shadow root, and the contribution reads again on it
 * (`useKitContentChanges`). No shell code is involved.
 *
 * The other way, the host tells each anchor how many contributions show
 * there (`KitSlot`'s `onShown`, `MfeContentSlots`), and the anchor draws the
 * screen's `empty` line where none does: Objects says, naming no kit, that
 * nothing installed describes the organization's objects.
 */

import type { Extension, ExtensionPresentation } from '@gears-frontx/react';
import { UNDECLARED_ORDER, type ScreenLevel } from '@/app/mfe/screenLevels';

/** The type every slot contribution is an instance of (its schema is in `schemas/`). */
export const KIT_SLOT_EXTENSION_TYPE =
  'gts.frontx.mfes.ext.extension.v1~constructor_studio.shell.slots.contribution.v1~';

const slotDomain = (name: string) => `gts.frontx.mfes.ext.domain.v1~constructor_studio.shell.slots.${name}.v1`;

export const SHELL_SLOTS = {
  projectHeaderStatus: { name: 'project.header.status', domainId: slotDomain('project_header_status') },
  screenToolbarActions: { name: 'screen.toolbar.actions', domainId: slotDomain('screen_toolbar_actions') },
  screenPanels: { name: 'screen.panels', domainId: slotDomain('screen_panels') },
  projectOverviewLead: { name: 'project.overview.lead', domainId: slotDomain('project_overview_lead') },
  projectOverviewContent: { name: 'project.overview.content', domainId: slotDomain('project_overview_content') },
  projectOverviewSide: { name: 'project.overview.side', domainId: slotDomain('project_overview_side') },
  projectOverviewRepositories: { name: 'project.overview.repositories', domainId: slotDomain('project_overview_repositories') },
  projectSourcesContent: { name: 'project.sources.content', domainId: slotDomain('project_sources_content') },
  projectSourcesList: { name: 'project.sources.list', domainId: slotDomain('project_sources_list') },
  projectSettingsRepositories: { name: 'project.settings.repositories', domainId: slotDomain('project_settings_repositories') },
  projectFrame: { name: 'project.frame', domainId: slotDomain('project_frame') },
  projectFilesContent: { name: 'project.files.content', domainId: slotDomain('project_files_content') },
  organizationOverviewContent: { name: 'organization.overview.content', domainId: slotDomain('organization_overview_content') },
  organizationInboxContent: { name: 'organization.inbox.content', domainId: slotDomain('organization_inbox_content') },
  organizationWorkspacesContent: { name: 'organization.workspaces.content', domainId: slotDomain('organization_workspaces_content') },
  workspaceProjectsContent: { name: 'workspace.projects.content', domainId: slotDomain('workspace_projects_content') },
  adminProfileConnections: { name: 'admin.profile.connections', domainId: slotDomain('admin_profile_connections') },
  adminObjectsContent: { name: 'admin.objects.content', domainId: slotDomain('admin_objects_content') },
  adminConnectionsContent: { name: 'admin.connections.content', domainId: slotDomain('admin_connections_content') },
  adminGitSpacesContent: { name: 'admin.git-spaces.content', domainId: slotDomain('admin_git_spaces_content') },
  projectSettingsBuild: { name: 'project.settings.build', domainId: slotDomain('project_settings_build') },
} as const;

export type ShellSlot = (typeof SHELL_SLOTS)[keyof typeof SHELL_SLOTS];

export interface SlotPresentation extends ExtensionPresentation {
  label: string;
  /** The label in other languages, by language code: what the slot names it by when it does not come up. */
  labels?: Readonly<Record<string, string>>;
  kit?: string;
  /**
   * Shown wherever the deployment runs `kit`, installed here or not: a
   * built-in kit's answer to what another organization sent this one (an
   * invitation). Without it a contribution shows only where its kit is installed.
   */
  everyOrganization?: boolean;
  level?: string;
  /** The route of the screen the contribution goes with. */
  screen?: string;
}

export type SlotContribution = Extension & { presentation?: SlotPresentation };

/** Where a slot is drawn now. */
export interface SlotPlace {
  level: ScreenLevel;
  /** The route of the item on screen (its section's, when it has one). */
  screenRoute: string | null;
  /** The kits installed here; `null` while unknown, which hides nothing. */
  installed: ReadonlySet<string> | null;
  /**
   * The kits the deployment runs, for a contribution marked `everyOrganization`;
   * `null` or absent while unknown, when only the kits installed here count.
   */
  running?: ReadonlySet<string> | null;
}

/** Whether `presentation`'s kit lets it show at `place`. */
function kitFits(presentation: SlotPresentation | undefined, place: SlotPlace): boolean {
  const kit = presentation?.kit;
  if (!kit || place.installed === null || place.installed.has(kit)) return true;
  return presentation?.everyOrganization === true && !!place.running && place.running.has(kit);
}

export function orderOf(extension: SlotContribution): number {
  return extension.presentation?.order ?? UNDECLARED_ORDER;
}

/** The contributions that show at `place`, in their order. */
export function slotContributions(extensions: readonly SlotContribution[], place: SlotPlace): SlotContribution[] {
  return extensions
    .filter((extension) => {
      const presentation = extension.presentation;
      if (!kitFits(presentation, place)) return false;
      if (presentation?.level && presentation.level !== place.level) return false;
      if (presentation?.screen && presentation.screen !== place.screenRoute) return false;
      return true;
    })
    .sort((a, b) => orderOf(a) - orderOf(b) || a.id.localeCompare(b.id));
}
