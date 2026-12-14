/**
 * Layout Component
 *
 * Main layout orchestrator for the application.
 */

import React, { useCallback, useEffect, useState } from 'react';
import { fetchCurrentUser, fetchAppContext } from '@/app/actions/bootstrapActions';
import { Header } from './Header';
import { LevelTabs } from './LevelTabs';
import { RuntimeKits } from './RuntimeKits';
import { AvailableScreens } from './AvailableScreens';
import { Screen } from './Screen';
import { KitDock } from './KitDock';
import { Popup } from './Popup';
import { Overlay } from './Overlay';
import { OverlayDialog } from './OverlayDialog';
import { OrganizationAccessGate, useHasNoOrganization } from './OrganizationAccessGate';
import { useLiveChannelFollowsOrganization, useLiveChannelOpen } from '@/app/live/useLiveChannel';
import { Presence } from './Presence';
import { shownLayout, useShellLayout, useSidebarCollapsed } from '@/app/preferences/shellLayout';
import { useRecordRecentProject } from './sidebar/recentProjects';
import { ScreenBar, SidebarNav, useNarrowViewport } from './sidebar/SidebarLayout';
import { useEditorShown } from '@/app/mfe/EditorActions';

export interface LayoutProps {
  children?: React.ReactNode;
}

export const Layout: React.FC<LayoutProps> = ({ children }) => {
  // An authenticated person with no organization membership gets the onboarding
  // state instead of the mounted screen (ADR-0011 §3). The top bar stays — they
  // still need the account menu and a way to sign out — but its context slot has
  // nothing to offer and the screen below has no scope to render in.
  const noOrganization = useHasNoOrganization();
  // The Layout is mounted only behind the AuthGate: the live channel is open
  // exactly while somebody is signed in (app/live/liveChannel.ts).
  useLiveChannelOpen();
  // …listening to the organization on screen, not only the person's home tenant.
  useLiveChannelFollowsOrganization();

  useEffect(() => {
    fetchCurrentUser();
    fetchAppContext();
  }, []);

  // The person's layout (`shell.layout`): the top bar, or the sidebar. Both
  // draw the same levels' tabs and mount the same screen, which keeps its
  // place in the tree below, so switching moves the chrome and not the screen.
  // A phone gets the sidebar as a drawer whatever was chosen (`shownLayout`).
  const [chosen] = useShellLayout();
  const [collapsed, setCollapsed] = useSidebarCollapsed();
  const narrow = useNarrowViewport();
  const layout = shownLayout(chosen, narrow);
  const [drawerOpen, setDrawerOpen] = useState(false);
  const closeDrawer = useCallback(() => setDrawerOpen(false), []);
  const openDrawer = useCallback(() => setDrawerOpen(true), []);
  // Over the IDE the sidebar folds to its rail by itself, each time the IDE
  // opens: the editor wants the width. Unfolding it there lasts while the IDE
  // stays open and leaves the person's own choice (`collapsed`) as it was.
  const editor = useEditorShown();
  const [unfoldedOverEditor, setUnfoldedOverEditor] = useState(false);
  // Reset while rendering, not in an effect: the IDE closing drops the unfold
  // in the same render, without a second pass.
  const [editorBefore, setEditorBefore] = useState(editor);
  if (editor !== editorBefore) {
    setEditorBefore(editor);
    if (!editor) setUnfoldedOverEditor(false);
  }
  const folded = editor ? !unfoldedOverEditor : collapsed;
  const toggleRail = useCallback(
    () => (editor ? setUnfoldedOverEditor((was) => !was) : setCollapsed(!collapsed)),
    [editor, collapsed, setCollapsed]
  );
  // What "Recent projects" lists, kept in either layout.
  useRecordRecentProject();

  const sidebar = layout === 'sidebar';
  // Folded to its rail, the sidebar keeps only its icons.
  const rail = sidebar && folded && !narrow;
  const inset = sidebar && !narrow && !noOrganization;

  return (
    <div
      className={
        sidebar ? 'flex h-full w-full overflow-hidden bg-[var(--sidebar)]' : 'flex h-full w-full flex-col overflow-hidden'
      }
      data-shell-layout={layout}
    >
      {/* The sidebar layout's navigation (the designer's). */}
      {sidebar && !noOrganization && (
        <SidebarNav
          rail={rail}
          onToggleRail={toggleRail}
          narrow={narrow}
          drawerOpen={drawerOpen}
          onCloseDrawer={closeDrawer}
        />
      )}
      {/* In the sidebar layout the screen sits on the sidebar as a card (the designer's). */}
      <div
        className={
          inset
            ? 'my-2 mr-2 flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-lg border border-border bg-card'
            : 'flex min-h-0 min-w-0 flex-1 flex-col'
        }
      >
        {/* Global top bar: brand, the path to the level in scope, session. In
            the sidebar layout, the bar that names the screen instead; a
            person with no organization keeps the top bar and its menu. */}
        {sidebar && !noOrganization ? (
          <ScreenBar
            rail={rail}
            narrow={narrow}
            drawerOpen={drawerOpen}
            onOpenDrawer={openDrawer}
            withScreen={!noOrganization}
          />
        ) : (
          <Header />
        )}

        {/* The level's tabs, then the screen they mount. Its name is in the path
            (ContextChain), the prototype's way (ADR-0069). The sidebar lists
            them itself, open or folded: no row over the screen there. */}
        {!noOrganization && !sidebar && <LevelTabs />}
        {/* Kits' screens loaded at run time, and a tile for any that did not come up. */}
        {!noOrganization && <RuntimeKits />}
        {/* Which screens a row inside a screen may lead to (kits installed here). */}
        {!noOrganization && <AvailableScreens />}
        {/* The screen, and beside it what a kit docks there (Studio AI). */}
        <div className="flex min-h-0 flex-1">
          <Screen>{noOrganization ? <OrganizationAccessGate /> : children}</Screen>
          {!noOrganization && <KitDock />}
        </div>
      </div>

      {/* Out of the flow, over everything: dialogs and overlays. */}
      <OverlayDialog />
      <Popup />
      <Overlay />
      {/* The heartbeat that puts this person in Admin › System's list, and the notes left for them. */}
      <Presence />
    </div>
  );
};

Layout.displayName = 'Layout';
