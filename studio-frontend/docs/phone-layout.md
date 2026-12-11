# The portal on a phone

The portal is read on a phone (about 390×844) for reviews and demos: sign in,
the organization and its projects, a project's Overview, Specs and domain
model, the Inbox (approve or decline), Releases with builds and deployments.
The IDE and the admin screens are not in scope.

## What the shell does under 900px

`NARROW_VIEWPORT_PX` (`src-app/app/layout/useNarrowViewport.ts`) is the one
breakpoint. CSS repeats it as `@media (max-width: 899.98px)`.

- **Navigation is a drawer.** `shownLayout` (`preferences/shellLayout.ts`)
  draws the sidebar layout under the breakpoint, even for a person who chose
  the top bar. The top bar's path and its row of buttons do not fit. The stored
  choice is left alone, so a wide window gets it back. The bar over the screen
  has the menu button (`data-sidebar-open`), and the drawer holds everything
  the top bar would: place switcher, Search, Inbox, the level's tabs, pins and
  the account menu.
- **16px gutter.** `--page-header-inset` is set to `--space-4` in
  `globals.css`. The kit's PageHeader reads it, and it inherits into every
  MFE's shadow root. The screen bar, the shell's panel slot, the project tab
  frame (`ProjectPage`) and the Inbox use the same gutter.
- **Tab rows scroll sideways** instead of wrapping (`LevelTabs.module.css`).
- **Tap targets are at least 32px:** the menu button, the drawer's rows, Pin
  and Tabs, and the Inbox's Done and Snooze buttons.
- **Wide tables** scroll inside the ui-kit `Table`'s own container. The page
  never scrolls sideways: `html` and `body` are `overflow: hidden`, and the
  screen container scrolls.

A screen that needs more than this adds its own
`@media (max-width: 899.98px)` block in its CSS module. Releases already has
one at 560px.

## How to check it

Measure in the running portal. A build tells you nothing about layout. Run the
dev server against a stand (`STUDIO_STAND=local`, see [stands.md](stands.md)),
then drive headless Chrome over CDP with
`Emulation.setDeviceMetricsOverride` at **390×844** (mobile, DPR 2) and at
**1440×900**. The MFEs render in shadow roots, so walk `shadowRoot`s when
querying.

Pages: sign-in; organization Overview; Workspaces / Projects; a project's
Overview, Specs, Domain model, Releases (builds, deployments, product link);
Inbox.

A page **fails** at 390 when any of these holds:

1. `document.scrollingElement.scrollWidth > innerWidth`, which means the page
   scrolls sideways.
2. A visible element's right edge is past `innerWidth`, and no ancestor with
   `overflow-x: auto|scroll` scrolls it. That is a clipped table or card.
3. No way to navigate: no `[data-sidebar-open]` button, or the drawer does not
   list the level's tabs.
4. A button, link, tab or input inside the viewport is smaller than 32px in
   either dimension. Inline text links inside prose are exempt.
5. The side gutter is not 16px. Check the header inset and the first card's
   left edge.

At **1440** the layout must not change. Compare screenshots before and after
for the same pages.
