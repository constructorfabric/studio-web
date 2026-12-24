---
type: adr
status: proposed
date: 2026-12-18
---

# ADR-0093: The IDE is a micro-frontend in the portal's document, not a frame

**ID**: `cpt-studio-adr-the-ide-is-a-micro-frontend-of-the-portal`

Status: **proposed** · Date: 2026-12-18 · Builds on ADR-0003 (a Theia session per workspace), ADR-0021 (an MFE entry may be a frame), ADR-0028 (the address decides where the shell is), ADR-0068 and ADR-0079 (kits, and a core and shell that name none), ADR-0080 (the IDE is a kit behind a core port; one bridge protocol) · Would narrow ADR-0021 for the IDE: the frame stays for VS Code, for sessions on another origin, on mobile, and as the fallback · Accepted only once the spike in [step 1](#step-1-the-spike) passes

## Table of Contents

<!-- toc -->

- [Context and Problem Statement](#context-and-problem-statement)
- [Decision Drivers](#decision-drivers)
- [What Theia's frontend assumes, read from its code](#what-theias-frontend-assumes-read-from-its-code)
- [Considered Options](#considered-options)
- [Decision Outcome](#decision-outcome)
  - [1. What "the IDE as a micro-frontend" means](#1-what-the-ide-as-a-micro-frontend-means)
  - [2. The session image offers a guest mode](#2-the-session-image-offers-a-guest-mode)
  - [3. The shell keeps one layer in the light DOM](#3-the-shell-keeps-one-layer-in-the-light-dom)
  - [4. The address, the gate and the device check](#4-the-address-the-gate-and-the-device-check)
  - [5. One IDE per document, kept while the document lives](#5-one-ide-per-document-kept-while-the-document-lives)
  - [6. Side by side, behind a switch](#6-side-by-side-behind-a-switch)
  - [Consequences](#consequences)
  - [Confirmation](#confirmation)
- [More Information](#more-information)
  - [What any host gains, and A does not own](#what-any-host-gains-and-a-does-not-own)
  - [Steps](#steps)
  - [Step 1: the spike](#step-1-the-spike)
  - [The scan behind the counts](#the-scan-behind-the-counts)
  - [Open questions](#open-questions)
- [Traceability](#traceability)

<!-- /toc -->

## Context and Problem Statement

The IDE screen (`kits/ide/mfe/mfe.json`, route `/space`) is a frame entry
(ADR-0021). The shell launches or reuses the project's session and gets its
address with the launch: `/studio/{id}/?token=…` on a cluster
(`studio_session/service.rs`, `session_url`; `rest.rs` adds the token). On the
Glasshouse edition it adds `studioLayout=glasshouse`
(the ide kit's `editor.url`, `kits/ide/shell/src/ideLayout.ts`), and publishes the address to
the frame property (`src-app/app/mfe/sharedContext.ts`, `publishFrameUrl`).
`MfeHandlerIframe` makes a frame for it, without a `sandbox`, inside the
screen's shadow root.

From there:

- The frontend nginx rewrites `/studio/{id}/` to the backend's
  `/cf/studio-session/v1/ide/{id}/` (`studio-frontend/nginx.conf.template`,
  `location /studio/`). The backend's proxy checks the device when Glasshouse
  asks for Construct Browser, and forwards HTTP and the websocket to the Pod
  (`studio-backend/src/studio_session/proxy.rs:121-176`).
- In the Pod, the gate (`kits/ide/theia/docker/entrypoint.sh:258-616`) swaps the token
  for an HttpOnly cookie, `studio_session_token_<workspace>`, `Path=/`, and
  redirects to `./` (`:497-511`). Every later request needs that cookie, the
  websocket included (`:589-602`).
  - A stale cookie gets a 401 with `X-Studio-Session: expired` (`:377-384`).
  - A watch script, injected into Theia's index page, checks every 30 s and
    sends the frame back to the gate (`:342-365`, `:541-563`). The portal sees
    the frame load without an answer, and launches again.
- The portal waits for the IDE to answer over the frame's `postMessage` bridge
  (`kits/ide/shell/src/frameBridge.ts`; ADR-0080 §4). It repeats
  `ide.init`/`studio.init` every 2 s until any message comes back, and timers
  decide the rest (`src-app/app/effects/editorSessionEffects.ts`). Pull request
  #1260 counts those timers from the frame's `load`.

What was seen on a stand:

1. **The load is slow and opaque.** Theia's `bundle.js` is 21 MB (5.8 MB
   gzipped) and is revalidated on every load. On a slow link it took 18–52 s
   from the page's start to the plugins' start. The portal sees only the
   frame's `load` event.
2. **The portal guesses from timers whether the frame is loading or dead.**
   Today a silent IDE is drawn again after 40 s and fails after 2 min. #1260
   changes that to 30 s after the latest load, 2 min after the latest load,
   and a 5 min cap.
3. **A stale cookie leaves an open frame whose socket is refused.** It stays
   refused until the watch script's next check and a relaunch round trip.
4. **Focus, keybindings and navigation are split between two documents.**
   - A key typed in the IDE never reaches the portal, and the other way round.
   - Theia "cannot join the shared history" (ADR-0028).
   - Leaving the IDE screen unmounts the frame, which loses unsaved buffers
     (#582; ADR-0021, Consequences).

The owner decided on 2026-12-18 that the IDE should be a micro-frontend, not
an iframe. This record covers four things:

- what that means concretely;
- what it buys and what it costs, checked against Theia's own code;
- which pain it does not answer;
- how to get there without breaking a running Studio.

## Decision Drivers

- Each pain above is answered, or this record says that it is not.
- The gate's cookie and Glasshouse's Construct Browser check hold exactly as
  today. Nothing on the request path is relaxed or exempted.
- A session's IDE frontend stays the version of that session's image. Images
  are chosen per edition and per session, and Theia's frontend and backend
  speak a version-specific RPC.
- The shell names no IDE (ADR-0079, ADR-0080). What the shell gains is
  generic, and the Theia specifics live in the `ide` kit and the image.
- A Studio running today keeps running. The frame is the fallback, side by
  side, until the new host has proved itself on a stand.
- The mobile Construct Browser (an Android WebView) keeps working, with the
  IDE framed as today: the document host is for the desktop
  ([open question 6](#open-questions)).

## What Theia's frontend assumes, read from its code

Read from Eclipse Theia at
[v1.75.0](https://github.com/eclipse-theia/theia/tree/v1.75.0), the version
`kits/ide/theia/browser-app/package.json` pins. Paths under `packages/` are Theia's;
`frontend-generator.ts` is `dev-packages/application-manager/src/generator/`.
The counts come from a throwaway scan
([below](#the-scan-behind-the-counts)). It covers the 37 `@theia` packages that
the product's generated frontend entry loads, and Studio's own IDE packages
under `kits/ide/theia/`, without tests.

| # | What Theia assumes | Where | What breaks in the portal's document | Remedy, and its cost |
|---|---|---|---|---|
| 1 | It owns `<body>` | `FrontendApplication.getHost()` returns `document.body` (`core/src/browser/frontend-application.ts:109-116`); `attachShell` attaches the shell there (`:166-169`) | The workbench covers the portal | `getHost` is `protected`: rebind `FrontendApplication` with the host given at mount. Cheap |
| 2 | Its listeners are global, and never removed | `registerEventListeners` (`:129-160`): `resize` on `window` (`:135`); keybindings on the window's document, `keydown` in the capture phase (`:137`, `core/src/browser/keybinding.ts:612-639`); `touchmove` with `preventDefault` on `document` (`:139`); `wheel` on `body` on macOS (`:142`); `dragenter`/`dragover`/`drop` with `preventDefault` on `document` (`:145-158`). The keybinding `Disposable` is dropped, and `FrontendApplication` has no `stop` | The portal stops scrolling by touch, its drop targets go dead, and Theia's shortcuts fire while the focus is in the portal | Override `registerEventListeners` to listen on the host, and the keybinding registry's listener with it (it takes a `Window`, so it is overridden too). The shell's own shortcuts become one list that both sides read. Moderate |
| 3 | The page's address is the backend's | `Endpoint` defaults its location to `self.location` (`core/src/browser/endpoint.ts:29-32`) and takes the path from it (`:42-53`); the socket.io path is `location.pathname` + `socket.io` (`core/src/browser/messaging/ws-connection-source.ts:222-231`). 15 `new Endpoint(` in 13 files; one is a module-level constant evaluated on import (`filesystem/src/browser/upload/file-upload-service-impl.ts:44`, `HTTP_UPLOAD_URL`). Studio's own code adds 9 reads of the location in 7 files, 6 `new Endpoint(` and 4 `document.baseURI` | Every REST URL and the socket point at the portal's route | The socket: rebind `WebSocketConnectionSource` (`createEndpoint`, `createSocketIoPath` are `protected`). `Endpoint` needs a patch, because it is constructed with `new` and once on import: its default location becomes the session's base, set before the bundle runs. `kits/ide/theia/patches/` already patches two Theia packages. Studio's reads go through one `ideBase()` helper. Moderate; the riskiest for correctness |
| 4 | Assets are relative to the page | The generated entry sets `self.MonacoEnvironment.getWorkerUrl` to `'./editor.worker.js'` (`frontend-generator.ts:85-87`); the plugin host is `new Worker(new URL('./plugin-worker.js', location.href))` (`plugin-ext/src/hosted/browser/plugin-worker.ts:32`); esbuild's `file` loader (`.wasm`, `kits/ide/theia/browser-app/esbuild.mjs`) has no run-time public path; mermaid and KaTeX resolve against `document.baseURI` (`kits/ide/theia/product-ext/src/browser/mermaid-view.js:57`, `katex-runtime.js:34`) | Workers, grammars and lazy scripts load from the portal's route | One base URL, given at mount, used by each. A `Worker` must be same-origin with the document, so only a session on the portal's origin can be mounted. Moderate |
| 5 | It writes the address, and reloads the page | `WorkspaceService` reads the workspace from `location.hash` (`workspace/src/browser/workspace-service.ts:205-207`) and writes it whenever the workspace is set (`:237-239`, `:284-286`); `document.title` (`core/src/browser/window/window-title-service.ts:116`); `window.location.reload()` (`core/src/browser/window/default-window-service.ts:204-210`), used by a workspace switch (`workspace-service.ts:652-657`) and by Studio's Glasshouse boundary (`kits/ide/theia/studio/src/browser/glasshouse-boundary.ts:198`); `beforeunload` / `pagehide` / `pageshow` (`default-window-service.ts:106-120`, `:179-187`). The Glasshouse layout is read from `window.location.search` (`kits/ide/theia/studio/src/common/studio-modes.ts:22-23`, in 4 places) | The IDE rewrites the shell's address (against ADR-0028) and its title, and a reload reloads the portal | Rebind `setURLFragment` and take the workspace and the layout from the mount's options. Title changes go to the shell. A reload becomes a restart request to the shell (§5). Moderate |
| 6 | Its CSS is the page's | `core/src/browser/style/index.css`: `:root` variables (`:52-105`); `html, body { overflow: hidden; height: 100vh }` (`:107-111`); `body` margin, font, background and border (`:113-120`); `a`, `code`, `blockquote` (`:127-140`); an outline on every `:focus:not(iframe)` (`:273-279`); `::selection` (`:281-283`). The theme adds its class to `body` and its colours to `documentElement` (`core/src/browser/color-application-contribution.ts:86-96`); there are classes on `body` for the OS (`common-frontend-contribution.ts:226`) and for offline (`connection-status-service.ts:217`). The other way round, the portal's Tailwind preflight and its `@layer base` rules on `*`, `html` and `body` (`studio-frontend/src-app/app/globals.css:42-59`) | Each side restyles the other | Scope Theia's element and `:root` rules to its host at build time, and keep the portal's base rules off that host (candidate: CSS `@scope` with a lower boundary). The cost is not known yet; the spike measures it |
| 7 | Overlays and dynamic styles go to `<body>` and `<head>` | Hovers (`core/src/browser/hover-service.ts:166`), breadcrumb popups (`breadcrumbs/breadcrumbs-service.ts:46-47`), dialogs (`dialogs.ts:291`), context menus (`menu/browser-context-menu-renderer.ts:50`); `<style>` elements in `<head>` (`decoration-style.ts:19`, `styling-service.ts:71`, `plugin-ext/src/main/browser/plugin-shared-style.ts:64`). 60 `body` uses in 28 files and 12 `head` uses in 7; Studio's own code adds 37 in 14 and 12 in 9 | In a shadow root, all of these land outside it, unstyled | Theia cannot live in the shadow root FrontX gives every container (ADR-0021) without patching dozens of places. It lives in the light DOM (§3). This decides the host |
| 8 | One application per document | `FrontendApplicationConfigProvider.set` throws when the configuration is already set (`core/src/browser/frontend-application-config-provider.ts:33-41`); Monaco's `StandaloneServices` are initialized once and bound to the first container (`monaco/src/browser/monaco-init.ts:17-28`, `:204-236`); `window.theia.container` and `self.MonacoEnvironment` are set by the generated entry (`frontend-generator.ts:85`, `:159`); contributions stop only on unload (`frontend-application.ts:130-134`, `:318-330`) | A Theia frontend cannot be unmounted and mounted again in the same evaluation. A second evaluation of the bundle gets fresh module state, but leaves the first one's listeners, socket, timers and heap behind, and two versions' global CSS would fight | One IDE per document, mounted once, kept while the document lives (§5) |
| 9 | Storage is keyed by the page's path | `LocalStorageService` keys are `theia:${location.pathname}:${key}` (`core/src/browser/storage-service.ts:88-94`); Monaco's IndexedDB `theia-monaco` and the theme preload's `theme.background` (`core/src/browser/preload/theme-preload-contribution.ts:27`) are per origin | Layouts would follow the portal's route | The IDE is already on the portal's origin, so nothing new is shared. Rebind the `prefix` to the session's base. Cheap |
| 10 | Webviews are frames under the IDE's address | A webview is an `iframe` whose `src` is the external endpoint plus `/index.html?id=…` (`plugin-ext/src/main/browser/webview/webview.ts:280-291`); the endpoint is built with `Endpoint` and `/webview` (`webview/webview-environment.ts:40-61`); its page registers `service-worker.js` relative to itself (`webview/pre/host.js:77`) | Nothing, once #3 is fixed: they stay frames under `/studio/{id}/webview/` | The worker's scope, and the gate's and the proxy's exemption for its script (`entrypoint.sh:470-475`, `proxy.rs:117-119`), hold as they are. Cheap |
| 11 | Frontend and backend are one version | The frontend talks to its backend in JSON-RPC over `/services` (`core/src/common/messaging/handler.ts:19`); the plugin host and Studio's own extensions run on both sides | A frontend of another version than its session's backend breaks | Load the frontend from the session (§2) |

Two findings settle most of the design:

- **#7: Theia does not fit in a shadow root.** It goes into a light-DOM layer
  that the shell owns.
- **#8: a Theia frontend has no teardown.** It is mounted once per document.

Everything else is a rebind in the product's own extension, one patch
(`Endpoint`), or a base URL handed down. Each one is checked by the spike.

## Considered Options

- **A. The session's own Theia frontend, mounted in the portal's document.**
  - The `ide` kit loads the guest entry of the session's image from the
    session's own path (`/studio/{id}/…`).
  - It mounts it into a light-DOM element the shell keeps, and gives it the
    session's base path.
- **B. Theia's frontend as a federated module of the portal.** One version
  serves every session.
- **C. Keep the frame, and make it feel like part of the document.**
  - A persistent frame layer.
  - Boot phases, focus and a list of keys over the bridge.
  - The portal renews the cookie itself.
- **D. Serve the portal's document at the session's path**, so that Theia's
  `location` assumptions hold unpatched.
- **E. Option A, in a shadow root.**

**A** answers pains 2, 3 (in part) and 4, and keeps the version the session's.

- **One document.**
  - One focus model, and one keyboard stream with one arbiter.
  - One history, and one accessibility tree.
  - Drag and drop between the portal and the editor.
- **No lost buffers.** Kept alive, the IDE no longer loses its buffers when the
  person goes to another screen (#582 for in-portal navigation). Theia's own
  `beforeunload` veto then covers a reload or a closed tab.
- **Exact state, without a handshake.**
  - The portal loads the script itself, so it has `onload` and `onerror`, and
    the bytes through a streamed `fetch`.
  - It reads Theia's application states directly: `init`,
    `started_contributions`, `attached_shell`, `initialized_layout`, `ready`
    (`frontend-application.ts:81-100`).
  - It reads the socket's open and close directly
    (`ws-connection-source.ts:57-65`).
  - The bridge's messages (`kits/ide/bridge/protocol.json`, `frame.v2`, the `ide.*`
    names) become calls and events on a handle: no origin to pin, no `init`
    repeated every 2 s.
- **Stale cookies.** The portal sees the 401 itself, renews the cookie with a
  `fetch`, and socket.io's endless reconnection succeeds
  (`ws-connection-source.ts:209-216`). The Theia backend keeps the connection
  for 10 minutes (`frontendConnectionTimeout`,
  `kits/ide/theia/browser-app/package.json`), so the IDE resumes where it was. The
  cookie goes stale only when the session was relaunched, and then the backend
  is new: the frontend must restart, and in A that restarts the whole document
  (§5).

A costs:

- the guest mode in the image (findings #1–#6 and #9);
- a shell layer outside FrontX's shadow root;
- one IDE per document;
- a restart of the IDE reloads the portal;
- the IDE must be on the portal's origin.

For the gate, device trust and mobile, see §4 and §6.

**B** is rejected. It breaks #11:

- Every session's image would have to run the portal's Theia version, so a
  session started before an upgrade breaks after it, and an edition can no
  longer choose its image.
- Theia's build is not a federation remote. It is an esbuild IIFE with workers
  and wasm at relative URLs, and FrontX's Module Federation handler evaluates
  each load as a chain of `blob:` URLs
  (`studio-frontend/src/build/mf-gts.ts:617-621`).
- All of A's costs in the document stay.
- The two sides share little worth sharing: both are on React 19, and the
  21 MB is Theia's own.

B costs the most and buys nothing over A.

**C** answers pain 2 and pain 3 almost as well as A, and pain 4 only in part.

- **Boot phases.**
  - The gate already injects one script into Theia's index page.
  - A second one can post load phases to the parent before the bridge's
    handshake.
  - The bridge can then carry Theia's application states.
- **Cookies.** The cookie is `Path=/` on the portal's host
  (`entrypoint.sh:502`), so the portal can renew it, and the frame's socket
  reconnects. A relaunched session still restarts the IDE, but only the frame.
- **Keep-alive.** A frame created in a persistent shell layer, and hidden
  rather than removed, keeps its buffers. An `iframe` reloads when it is moved
  in the DOM, so it must be born in that layer.
- **Focus and keys, in part.** The bridge forwards a list of keys and focuses
  the frame when it is shown. Two documents remain.
- **Cost and trust.** It needs no Theia patch and stays within ADR-0021. The
  gate, the device check and mobile are unchanged.

C is the fallback if A fails the spike. The frame stays VS Code's host in any
case: it has no guest mode, and no frame channel either (ADR-0080 §4).

**D** is rejected.

- It ties the shell's address to one session, against ADR-0028.
- nginx would have to tell a document navigation from the IDE's own requests
  under the same path.
- Findings #1, #2 and #5–#8 remain.

**E** is rejected by finding #7: 60 + 37 attachments to `body` and
12 + 12 to `head`, each to be redirected into the shadow root.

## Decision Outcome

Chosen option: **A, in the form below, behind a switch, with the frame kept as
the fallback.** This is proposed until the spike passes. If it fails, C is the
decision, and this record is rewritten for C.

The record's own wording of what A buys is narrower than "an MFE is faster":

- A gives one document and exact state.
- It does not make the 21 MB smaller.
- The load time is won by changes that help any host
  ([below](#what-any-host-gains-and-a-does-not-own)), and those come first.

### 1. What "the IDE as a micro-frontend" means

- The IDE's frontend runs in the portal's document, in the portal's
  JavaScript realm, on the portal's origin. The `ide` kit's screen mounts it
  into a layer that the shell keeps (§3).
- Its code is the session's. The kit loads the session image's guest entry from
  the session's path, and the portal ships no Theia.
- It is a micro-frontend in the shell's sense:
  - a mount into a container;
  - a handle in place of a bridge;
  - a lifecycle the shell drives.

  It is not a Module Federation remote, and it does not sit in a FrontX shadow
  root (#7).

### 2. The session image offers a guest mode

This is the `ide` kit's side, built in `kits/ide/theia/`.

**One bundle, two ways to start.**

- Without a guest configuration, the bundle starts as today, in a frame.
- With a configuration set on
  `globalThis[Symbol.for('constructor-studio.ide.guest')]` before the script
  runs, it attaches nothing. It exposes `mount(host, options)`, which returns a
  handle.

The options are:

- the session's base URL (`/studio/{id}/`);
- the workspace (instead of the hash);
- the layout (`glasshouse`, instead of `?studioLayout=`);
- the theme and the language.

The handle carries:

- the application's state and the socket's state;
- the protocol's `ide.*` messages, as calls and events, with the names of
  `frame.v2`;
- `focus()`;
- `resized()`, which the layer's `ResizeObserver` calls in place of the
  window's `resize`;
- the title and the dirty count;
- `onRestart`, which fires when Theia would reload.

**What the guest mode changes**, from the findings:

- **Rebinds in Studio's extension:**
  - `FrontendApplication`: the host and its listeners;
  - the keybinding registry's listener;
  - `WebSocketConnectionSource`;
  - the `LocalStorageService` prefix;
  - `WorkspaceService.setURLFragment`;
  - the window title;
  - the window service's reload and unload.
- **One patch:** `Endpoint`'s default location.
- **One base URL**, for Monaco's worker, the plugin worker, esbuild's `file`
  assets, mermaid and KaTeX.
- **Studio's own reads** of the location go through `ideBase()`.
- **A build step** that scopes Theia's element and `:root` rules.

Theia is extended rather than patched where it can be (ADR-0032).
`Endpoint` is the exception, for the reason in #3.

**Versioning.**

- The contract gets a version in `kits/ide/bridge/protocol.json`
  (`guest: { "version": 1 }`).
- The runtime's capabilities (ADR-0080 §2) gain `in_document`, so the
  session's REST answer says what the image can do before anything is loaded.
- An image without it is framed, as an image without `ide.*` was answered in
  `studio.*` (ADR-0080 §4).

### 3. The shell keeps one layer in the light DOM

**Why a layer.** FrontX makes every container a shadow root with
`:host { all: initial }` (ADR-0021). Theia's overlays and dynamic styles go to
`document.body` and `document.head` (#7). So the shell gains a generic port: a
**persistent layer**.

- It is a light-DOM element under the shell's root.
- It is placed over a screen's slot while that screen is shown.
- It is hidden, not removed, when the screen is not shown, and released when
  the kit lets it go.
- It names no IDE (ADR-0079). The `ide` kit's screen keeps a placeholder in its
  slot and asks for the layer.
- The same port can carry today's frame. Born in the layer, the frame is kept
  alive as well (C's keep-alive). That makes the layer the first thing to build
  ([Steps](#steps)).
- Whatever it holds, a hidden IDE keeps its socket: a frame in the layer as
  much as an IDE in the document. So presence follows visibility from the
  moment the layer exists, for both hosts
  ([open question 3](#open-questions)).

**CSS.**

- Theia's element and `:root` rules are scoped to the layer by the image's
  build.
- The portal's base rules are kept off the layer. The candidate is CSS `@scope`
  with a lower boundary, which Chromium has from 118, and Construct Browser on
  the desktop (Electron) is Chromium. Other desktop browsers are to be
  checked.
- The spike shows what is left over.

**Keys, touch and drops.**

- Theia listens on the layer, not on the document.
- The shell's own shortcuts are one list, which the portal handles first.
- `touchmove` and drop handling apply to the layer only.

### 4. The address, the gate and the device check

**The request path is unchanged.**

- The address stays `/studio/{id}/`.
- nginx, the backend's proxy and the gate are unchanged on the path: every
  request of the IDE still goes through the proxy's device check
  (`proxy.rs:130-134`) and the gate's cookie (`entrypoint.sh:497-515`,
  `:596-602`).
- Construct Browser's panel stamps its token on every request of the page, its
  workers and, by construction, its websockets (`docs/glasshouse/construct-browser.md`).
  Nothing is exempted beyond today's webview worker script.

**The cookie is fetched, not navigated to.**

- The portal exchanges the token for the cookie with a `fetch` before it loads
  the guest entry. A same-origin `fetch` stores the gate's `Set-Cookie` as a
  navigation does.
- Proposed in the gate: `POST /__studio_session_cookie__`, with the token in a
  header. It answers `204` and the same cookie, so the token is in no URL.
  Today it is in the frame's first address, and so in the request line that
  the portal's nginx logs by default (`nginx.conf.template` sets no
  `access_log` of its own). The `?token=` navigation stays for the frame.

**The stale-cookie check moves to the portal.**

- The portal asks `__studio_session_check__` itself: when the tab becomes
  visible, when the network comes back, and when the socket closes.
- It renews the cookie when the answer is expired.
- No watch script is injected in guest mode, because there is no index page.

**Trust is the same as today.**

- The frame is already same-origin and unsandboxed, and script in the IDE
  already reaches the portal's `sessionStorage`
  (`docs/theia-bridge-contract-v1.md` §6, Trust).
- What A changes: a separate origin for `/studio/`, which the contract names as
  "the step if the boundary has to hold", is not open while the IDE is in the
  document. Workers (#4) and the layer need the one origin; the owner accepted
  this on 2026-12-18 ([open question 1](#open-questions)).

### 5. One IDE per document, kept while the document lives

**Mount once, hide on leaving.**

- The IDE is mounted once per document.
- Leaving the IDE screen hides the layer. The workbench, its buffers and its
  socket stay.

**Another project's IDE reloads the document.**

- Opening another session's IDE while one is mounted makes the shell load the
  document again at the new address.
- ADR-0028 makes that lossless for the portal's own state.
- If there are unsaved edits, Theia's `beforeunload` veto asks first.

**A restart reloads the document the same way.** These are the cases:

- Theia asks for a reload: a workspace switch, or an extension's "reload to
  apply".
- A relaunch is found behind a renewed cookie.

In each, `onRestart` reaches the shell, and the shell reloads the document.

**Stop and memory.**

- Stopping the session unmounts nothing. The layer shows the stopped state, and
  the next open reloads.
- The workbench's heap, and its plugin worker, stay for the life of the
  document: one IDE per tab. Today a frame holds the same, but only while it
  is shown.

### 6. Side by side, behind a switch

**The switch.** A deployment setting, `frontend.ideHost: frame | document`
(Helm, rendered into `env.js`). The default is `frame`.

**When the IDE is mounted in the document.** All of these must hold:

- the setting says `document`;
- the session's `ide.capabilities` has `in_document`, with a guest version the
  portal speaks;
- the session's address is on the portal's origin. A Docker (Loopback) session
  on its own port is framed;
- the IDE is Theia. VS Code has no guest mode;
- the portal runs on a desktop. A mobile browser, the Android Construct
  Browser's WebView included, is framed
  ([open question 6](#open-questions)). The portal tells it from the
  User-Agent, which it already reads for Construct
  (`src-app/app/config/constructBrowser.ts`).

Otherwise the IDE is today's frame, unchanged.

**Falling back.** If mounting fails, the IDE falls back to the frame once, and
says so.

**What stays.**

- ADR-0021's frame entry stays, for VS Code, other origins, mobile and the
  fallback. For VS Code it is the host only: the portal reaches it through
  the backend's control calls and studio-events, never the frame's
  `postMessage` (ADR-0080 §4).
- The bridge's message names are the same on both of Theia's hosts
  (`frame.v2`), so the kit's code that builds them is shared.

**Mobile.** The document host is not used on mobile
([open question 6](#open-questions)). The Android Construct Browser, and any
other mobile browser, keeps today's frame, with the gate, the device check and
the webview worker's exemption as they are. Theia on a phone is no better or
worse than it is today.

### Consequences

- Good: one focus model, one keyboard stream, one history, one accessibility
  tree, and drag and drop between the portal and the editor.
- Good: the portal knows the IDE's state, from the script's load to `ready`
  and the socket, without timers or a handshake. The editor-session timers of
  #1260 become a fallback for the frame.
- Good: a stale cookie is renewed without a frame round trip. A session whose
  backend survived resumes in place.
- Good: the buffers survive leaving the IDE screen, and closing the tab asks
  first.
- Good: the token is in no URL. This holds for the frame too, once the gate's
  `POST` exists.
- Bad: a guest mode to maintain in the image, built on Theia internals:
  `protected` methods of `FrontendApplication`, `WorkspaceService` and
  `WebSocketConnectionSource`, and one patch. Every Theia upgrade has to pass
  the guest contract test.
- Bad: two IDE hosts in the portal, for as long as VS Code, Loopback sessions
  and old images exist.
- Bad: one IDE per document. Switching to another project's IDE, and every IDE
  restart, reload the portal.
- Bad: the IDE must share the portal's origin while it is in the document. The
  separate origin for `/studio/` stays closed while the switch is on.
- Bad, until presence follows visibility: a hidden IDE keeps its socket,
  framed in the layer or in the document, and the proxy counts an open
  websocket as presence (`proxy.rs:229`). Decided: presence follows
  visibility ([open question 3](#open-questions)), so a session still idles
  out while its IDE is hidden, whichever host holds it.
- Neutral: the bytes are the same. Theia's bundle stays the session's, at its
  size.

### Confirmation

- The spike's criteria ([step 1](#step-1-the-spike)), on a stand, recorded
  here before this record is accepted.
- A contract test of the guest version against `kits/ide/bridge/protocol.json`, on
  the Theia side and in the portal's `ide` kit, beside the existing protocol
  tests.
- An end-to-end test (ADR-0029: few) that opens a file with
  `ideHost: document`. The frame's tests stay as they are.

## More Information

### What any host gains, and A does not own

Pain 1 is mostly not about the frame. These help C as much as A, and come
first:

- **A cacheable bundle.**
  - Today the bundle has fixed names (`bundle.js`, `bundle.css`: the entry
    point `bundle` and `assetNames: '[name]'` in the generated esbuild
    options), so it is revalidated on every load.
  - Hashed names and `Cache-Control: immutable` make a second visit fetch
    nothing.
- **The download overlaps the Pod's start.**
  - Today the bundle comes from the Pod, so it cannot be fetched before the Pod
    serves.
  - Served from an address that does not need the Pod (per image version), it
    can be prefetched while the session starts
    ([open question 5](#open-questions)).
- **Boot phases from Theia's states:** over the bridge in a frame, and on the
  handle in the document.
- **The portal renews the cookie and checks the session.** The gate's `POST`
  exchange and check loop of §4 serve both hosts.

### Steps

1. **The spike** ([below](#step-1-the-spike)). Throwaway; not merged.
2. **Gains for any host.** These do not wait for the spike's result:
   - hashed, immutable assets;
   - the gate's `POST` exchange and the portal's check loop;
   - boot phases over the bridge.
3. **The shell's persistent layer port.** The `ide` kit puts today's frame in
   it, which brings keep-alive and #582 for in-portal navigation.
   - Presence by visibility comes with it (open question 3): a hidden frame
     keeps its socket open, so without it the session would never idle out.
4. **The guest mode in the image**, with the `in_document` capability and the
   `guest` version in `kits/ide/bridge/protocol.json`, and a contract test.
   - With no guest configuration, the image behaves exactly as today.
5. **The `ide` kit's in-document host**, behind `ideHost: document`, off by
   default.
   - The bridge on the handle, the restart as a document reload, and the
     fallback to the frame.
6. **Measure on a stand, both hosts side by side:**
   - the time to `ready`;
   - the wrong reloads and the failures;
   - the heap after an hour;
   - Glasshouse in Construct Browser on the desktop, and on Android that the
     IDE is still framed.

   Then flip the default per edition, and narrow ADR-0021's consequences for
   the IDE.

### Step 1: the spike

The riskiest assumption is this: Theia's frontend, loaded from a running
session's `/studio/{id}/` into a light-DOM element on a portal route, connects
to its backend through the gate. It must work there with the rebinds and the
one patch above, without breaking the page around it, and without being
broken by it.

Method:

- Build the session image on a throwaway branch, with the rebinds as a
  throwaway extension and the `Endpoint` patch.
- Launch a session from that image on a stand.
- Use a test page that the portal's nginx serves on a route outside `/studio/`,
  with the portal's `globals.css`.

It passes when all of these hold:

- [ ] The page mounts the session's IDE into a light-DOM element half the
  page wide. It loads `bundle.js` and `bundle.css` from `/studio/{id}/`, after
  a `fetch` set the gate's cookie: no navigation and no frame.
- [ ] The socket connects through `/studio/{id}/socket.io`.
  - [ ] The Explorer lists the workspace.
  - [ ] A file opens in Monaco with syntax colouring (the wasm grammar engine
    and the editor worker).
  - [ ] A frontend plugin activates (the plugin worker).
  - [ ] An extension's webview renders, and its service worker registers under
    `/studio/{id}/webview/`.
  - [ ] A terminal opens.
- [ ] The network log shows no request of the IDE outside `/studio/{id}/`.
  - [ ] The page's address and title do not change.
  - [ ] Theia's `localStorage` keys carry `/studio/{id}/`.
- [ ] Outside the element:
  - [ ] the page scrolls by touch (a desktop touch screen, or Chrome's
    device mode);
  - [ ] a key typed in a portal input runs no Theia keybinding;
  - [ ] a file dropped on a portal drop zone arrives.
- [ ] CSS:
  - [ ] Screenshots of the page with and without the IDE mounted are the same
    outside the element.
  - [ ] Inside it, the IDE matches the framed IDE: layout, fonts, focus
    outline, menus, hovers and dialogs. The differences are listed.
- [ ] With the Construct check on, every request of the IDE carries
  `Construct/` and is let through. A desktop browser without it is refused, as
  in a frame.
- [ ] Cut the session's route for 30 s and restore it: the IDE resumes without
  a reload.
- [ ] A second session mounted in the same page: what breaks is recorded (the
  expectation is #8's).
- [ ] What it took is recorded: the rebinds and patches with their line counts,
  and the heap after the mount and after ten minutes of use.

It fails in either of these cases:

- the socket or the workbench needs more than a handful of patched Theia files
  beyond `Endpoint`;
- the CSS criteria cannot be met without restyling the portal.

If it fails, C is the decision.

### The scan behind the counts

The scan is a throwaway Node script, not committed. It counted these patterns
in the non-test sources under `src/browser`, `src/common`, `src/main/browser`,
`src/hosted/browser` and `src/plugin`.

- The Theia column covers, at v1.75.0, the 37 `@theia` packages that the
  product's generated frontend entry loads.
- The Studio column covers `kits/ide/theia/studio`, `product-ext`, `gearbox-studio`,
  `studio-kits-view` and `drawio-editor`.

| Pattern | Theia | Studio's own |
|---|---|---|
| reads the location (`window`/`self.location`, `location.*`) | 24 in 12 files | 9 in 7 files |
| `new Endpoint(` | 15 in 13 | 6 in 5 |
| `document.baseURI` | 0 | 4 in 4 |
| `location.reload(` | 2 in 2 | 1 in 1 |
| writes the address (`location.hash =`, `replace`, `history.*`) | 2 in 1 | 0 |
| `document.body`, `ownerDocument.body` | 60 in 28 | 37 in 14 |
| `document.head`, `<head>` by tag name | 12 in 7 | 12 in 9 |
| `addEventListener` on `window` or `document` | 47 in 26 | 22 in 11 |
| `new Worker(` | 1 in 1 | 0 |
| writes `document.title` | 5 in 3 | 0 |

A count is a place to look, not a defect. Most `body` uses are overlays that
work in the light DOM as they are (#7), and most listeners are the shell's own.
The spike says which of them need a rebind.

### Open questions

All six were decided by the owner on 2026-12-18:

1. **The origin — decided: accepted.** The IDE shares the portal's origin for
   as long as it is in the document; a separate origin for `/studio/` is not
   open while the switch is on. The gate's cookie and the device check keep
   holding on every IDE request (section 4).
2. **Reloads — decided: accepted.** Switching to another project's IDE, and an
   IDE restart, reload the portal. A second, framed IDE on one page is not
   built now.
3. **Keep-alive and idling — decided: presence by visibility.** A browser
   counts as present on a session only while its IDE (or the portal's tab
   showing it) is visible: the portal reports presence while visible, and an
   open websocket alone no longer counts, so a hidden IDE's session still
   idles out under `idle_session_secs`. This changes the proxy's presence rule
   (`proxy.rs:229`) for any IDE the persistent layer holds, framed or in the
   document, and lands with the layer (step 3), since a frame hidden there
   keeps its socket too. It counts per browser: a session that another
   browser shows is still present (ADR-0030's shared session).
4. **Two hosts — decided: the frame stays for good.** It hosts VS Code,
   Loopback sessions and the fallback when the document host fails.
5. **Static assets apart from the Pod — decided: yes.** Each image's static
   frontend is served apart from the Pod, per image version, so the portal
   fetches it while the Pod starts; it helps the frame host too. Where it is
   served from is a design step of its own (candidates: the per-node prepull
   Pods, which already hold the image, or the frontend's nginx).
6. **Mobile — decided: the portal only, for now.** The document host targets
   desktop; the Android Construct Browser keeps today's behaviour (the frame),
   and the spike need not cover it. §6's mount conditions leave mobile out.

## Traceability

- **PRD**: [PRD](../prd/constructor-studio.md)
- **DESIGN**: [DESIGN](../design/constructor-studio.md)

This decision directly addresses the following requirements or design elements:

* `cpt-studio-fr-ide-session`
* `cpt-studio-component-portal-shell`
* `cpt-studio-component-session-image`
* `cpt-studio-component-session`
* `cpt-studio-interface-portal-ide-bridge`

Code this record reads, and the code that steps 2–5 would change:

- The portal:
  - `studio-frontend/src-app/app/mfe/MfeHandlerIframe.ts`
  - `src-app/app/mfe/sharedContext.ts`
  - `src-app/app/effects/editorSessionEffects.ts`
  - `kits/ide/shell/src/ideLayout.ts`
  - `kits/ide/shell/src/frameBridge.ts`
  - `kits/ide/shell/src/index.ts`
  - `src-app/app/ports/editorPort.ts`
  - `src-app/app/globals.css`
  - `kits/ide/mfe/mfe.json`
- The protocol: `kits/ide/bridge/protocol.json`.
- The image:
  - `kits/ide/theia/browser-app/package.json`
  - `kits/ide/theia/browser-app/esbuild.mjs`
  - `kits/ide/theia/studio/src/browser/portal-bridge-contribution.ts`
  - `kits/ide/theia/studio/src/common/studio-modes.ts`
  - `kits/ide/theia/patches/`
- The gate: `kits/ide/theia/docker/entrypoint.sh`.
- The proxy and nginx:
  - `studio-backend/src/studio_session/proxy.rs`
  - `studio-frontend/nginx.conf.template`
- Related ADRs:
  - [ADR-0003](0003-theia-sessions.md)
  - [ADR-0021](0021-an-mfe-entry-may-be-a-frame.md)
  - [ADR-0028](0028-the-address-decides-where-the-shell-is.md)
  - [ADR-0032](0032-the-desktop-gets-its-tools-as-extensions.md)
  - [ADR-0079](0079-core-knows-no-kit-kits-contribute-through-core-ports.md)
  - [ADR-0080](0080-the-ide-is-a-kit-behind-a-core-port-theia-or-vs-code.md)
