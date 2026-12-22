# space-mfe

The IDE kit's screen (`ide`), in the kit's own folder (`kits/ide/mfe`,
issue #1201). It has no code of its own to share: it names the shell SDK only
because every kit MFE does.

The editor screen: a frame package (ADR-0021) at the project level, the
project's **IDE** tab (`presentation.route: '/space'`). The shell mounts it when
the address names `screen=space`: from the tab, on the project's workspace, or
on an artifact, since opening one is a navigation (#320).

The frame loads the address in `…editor.session.frame_url.v1~`, the shell's
property for the editor's frame (before 2026-12-22 `…space.mfe.frame_url.v1~`,
which the shell still publishes for a bundle built then): the project's Theia
session, which the shell reuses or launches when the editor opens and publishes
once it answers (#322). The shell then talks to the IDE in the frame — the
theme, the member's token, the file to open — and calls the editor ready when
the IDE answers (#323, `docs/feature/editor-bridge.md`); the frame never reads
the portal's address.

The package's own page (`index.html`) is never what the frame shows: since
#322 the property holds the session's address or `null`. The package exists
for its `mfe.json` — the frame entry, its property, its placement — and its
`devUrl` only satisfies the manifest generator, which asks one of every frame
package.
