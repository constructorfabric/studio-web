# Glasshouse: the IDE only in Construct Browser

A Glasshouse deployment can open an IDE only in Construct Browser
(github.com/constructorfabric/construct), whose Glasshouse panel adds
`Construct/<version>` to its User-Agent. This page says what Studio checks,
where, and whether Construct's panel sends the token on every request the
check reads. It is a demo-grade check: a User-Agent is spoofable, so it keeps
honest people in the right browser and proves nothing about the device
(`studio-backend/src/studio_session/device.rs`).

## Turning it on

One setting, read by the backend and the portal both:

| Where | Setting |
|---|---|
| Helm | `backend.sessions.requireConstructBrowser: true` (renders `STUDIO_IDE_REQUIRES_CONSTRUCT` into the backend and the frontend Deployments) |
| Compose | `STUDIO_IDE_REQUIRES_CONSTRUCT=true` (backend and frontend services) |

Off by default, and not implied by the `glasshouse` edition.

### What a browser that is not Construct Browser sees

The IDE tab of a project draws "The IDE opens in Construct Browser" instead of
the editor (`studio-frontend/src-app/app/mfe/EditorSessionStatus.tsx`): why,
**Download Construct Browser** (a link, opened in a new tab), the download
address written out under it, and **Copy this link** to open the same page in
Construct Browser once it is installed. The portal itself keeps working in any
browser.

The shell knows nothing of Construct: the screen is the generic "this IDE
opens only in another browser", and the browser's name and download address
are the installation's. The Glasshouse edition values
(`deploy/helm/editions/glasshouse.yaml`) set Construct's:

| Where | Setting |
|---|---|
| Helm | `frontend.requiredBrowser.name`, `frontend.requiredBrowser.downloadUrl` (render `STUDIO_REQUIRED_BROWSER_NAME`, `STUDIO_REQUIRED_BROWSER_DOWNLOAD_URL` into the frontend Deployment); Glasshouse: `Construct Browser`, <https://github.com/constructorfabric/construct/releases> |
| Compose | `STUDIO_REQUIRED_BROWSER_NAME`, `STUDIO_REQUIRED_BROWSER_DOWNLOAD_URL` (frontend service) |

Unset name: a neutral wording, "the browser this installation requires".
Unset address: no download button and no address, only **Copy this link**.
`STUDIO_CONSTRUCT_DOWNLOAD_URL` (Helm `frontend.constructDownloadUrl`) is the
deprecated name of the address, still read when the new one is unset. Both are
read at container start (`/env.js`), so changing them needs no new image.

### The whole Studio, not only the IDE

A second, broader switch keeps the portal and its API in Construct Browser
too. It implies the IDE one.

| Where | Setting |
|---|---|
| Helm | `backend.requireConstructBrowser: true` (renders `STUDIO_REQUIRES_CONSTRUCT` into the backend and the frontend Deployments, and turns `STUDIO_IDE_REQUIRES_CONSTRUCT` on with it) |
| Compose | `STUDIO_REQUIRES_CONSTRUCT=true` (backend and frontend services) |

The Glasshouse edition overlay (`deploy/helm/editions/glasshouse.yaml`) sets
the IDE one only; the whole-Studio one is set where an installation wants it.
With the whole-Studio one on:

- **Portal** (the frontend's nginx). A request to anything nginx serves itself
  under `location /` (the page, each SPA route, `env.js`, the bundle) from a
  browser, meaning `Mozilla/` in the User-Agent, without `Construct/<version>`
  gets "Open Studio in Construct Browser" (`docker/construct-browser.html`,
  self-contained, English with a Russian line) with status 403. A
  `map $http_user_agent` and the refusal are rendered into the config only
  when the switch is on (`docker/16-construct-gate.envsh`, sourced by the
  image's entrypoint before `nginx.conf.template` is rendered). Not gated
  there: `/cf/` and `/studio/` (the backend checks those itself),
  `/.well-known/`, and anything that is not a browser: the image's
  `HEALTHCHECK` (`wget`), kubelet's probes (`kube-probe`), curl. Keycloak
  (`/auth`) and Gitea (`/gitea`) have their own ingress routes and never pass
  this nginx. `scripts/check-construct-gate.sh` asserts the rendered config;
  with `--live` it serves it from the image in a throwaway container and asks
  it as Chrome, as Construct Browser and as `wget`.
- **API** (the backend). A request from a browser without the token answers
  403 `DEVICE_NOT_TRUSTED`, the IDE check's refusal
  (`studio_session/device.rs`: `api_allowed`, `gate_api`). What is not a
  browser passes: MCP clients, Git, curl, Theia's node backend, build Jobs,
  webhooks, the platform's service-to-service calls. Health, readiness and
  metrics pass whoever asks, and the IDE proxy keeps its own check.
- **The portal in Construct Browser** works as before: env.js carries
  `IDE_REQUIRES_CONSTRUCT` as with the IDE switch.

Where the API check sits, and what it does not cover: the platform's
api-gateway (a vendored gear) assembles the router and has no hook for a
layer over every route. So the check is a layer each Studio gear puts on the
router as the last step of its `register_rest`. A layer wraps every route
registered before it, and gears register in an order that changes from start
to start, so together the Studio gears cover all Studio routes and every
platform route registered ahead of the last Studio gear; a platform route
registered after every Studio gear (file storage, chat, account management,
depending on the start) is not checked, nor is file storage's signed-URL
listener (`/api/file-storage-data`, its own port). The portal page is refused anyway,
so a person in another browser never gets as far as calling those. With the
switch off no layer is added. Like the IDE check, it reads a spoofable header.

## What Studio checks

- **Backend** (the decision). `POST /studio-session/v1/sessions` and every
  request through the IDE proxy `/studio-session/v1/ide/{id}/…` — the page,
  each asset, Theia's webviews (they share the IDE's origin,
  `THEIA_WEBVIEW_EXTERNAL_ENDPOINT={{hostname}}`) and the WebSocket upgrade —
  answer 403 `DEVICE_NOT_TRUSTED` without the `Construct/<version>` token
  (`proxy.rs`, `rest.rs`). Demo B runs the Kubernetes driver, so every IDE
  request passes this proxy. A Docker (Loopback) session is opened directly
  on its host port and is checked only at launch; the single-host demo is not
  a target.
- **Portal** (so nobody clicks into a refusal). The frontend's `env.js` carries
  `IDE_REQUIRES_CONSTRUCT` (`studio-frontend/docker/10-runtime-env.sh`). Where
  it is on and `navigator.userAgent` lacks the token
  (`src-app/app/config/constructBrowser.ts`):
  - the shell publishes the IDE route as refused
    (`refused: {"/space": "construct_browser"}` in the screens-available
    shared property, `src-app/app/layout/AvailableScreens.tsx`), and Project ›
    Overview shows Open IDE disabled with "Open this in Construct Browser to
    use the IDE." (`projects-mfe/.../overview/OverviewSection.tsx`);
  - opening the IDE screen anyway (a link, the URL) asks the backend nothing
    and shows the same reason (`editorSessionEffects.ts`, failure `device`).

Proposed: [ADR-0093](../adr/0093-the-ide-is-a-micro-frontend-in-the-portals-document-not-a-frame.md)
would mount the IDE in the portal's own document rather than a frame. Its
requests still go to `/studio/{id}/…` through the proxy's check and the gate's
cookie, so nothing above changes and nothing more is exempted. The one
difference is that they come from the portal's page instead of a frame, which
the table below covers already. That host is for the desktop only: on
Construct's mobile app the IDE stays framed.

## Does Construct's panel send the token everywhere?

Read from `constructorfabric/construct` `main` at 40dc801 (2026-12-01), via
`gh api`; nothing there was changed.

How the panel sets it (`app/src/browser-view.ts`, `BrowserPage.session()` and
`create()`; the Glasshouse page passes
`userAgent: (base) => glasshouseUserAgent(base, app.getVersion())`,
`app/src/glasshouse-view.ts`):

```ts
const ses = session.fromPartition(this.options.partition);   // 'persist:glasshouse'
ses.setUserAgent(this.options.userAgent(ses.getUserAgent()));
...
contents.setUserAgent(ses.getUserAgent());
```

`glasshouseUserAgent` (`app/src/glasshouse.ts`) is the Chromium UA with the
`Electron/…` and app tokens removed and ` Construct/<version>` appended last —
exactly the token `device.rs` and `constructBrowser.ts` look for.

So the token is set **twice, to the same string**: on the panel's own
session (`session.setUserAgent`, the network context's default: every request
of that partition) and on the page (`webContents.setUserAgent`, the frame
override, which `navigator.userAgent` also reports).

| Request from the panel | Carries `Construct/` | Evidence |
|---|---|---|
| Top-level page, navigations, redirects | yes | Construct e2e `app/tests/glasshouse.spec.ts` ("every request of the page, and of what it opens, names Construct and keeps Chrome"): `/` |
| `fetch`/XHR from the page | yes | same test: `/from-script` |
| iframe document and its `fetch` | yes | same test: `/frame`, `/from-frame` (the IDE is an iframe in the portal; Theia's webviews are iframes in it) |
| Dedicated worker script and its `fetch` | yes | same test: `/worker.js`, `/from-worker` |
| `navigator.userAgent` in page and worker | yes | same test (what the portal reads) |
| `window.open` / target=_blank | yes | `setWindowOpenHandler` loads it in the same panel, same session |
| WebSocket upgrade | yes by construction, **not tested** | Chromium sends the handshake's User-Agent from the frame's override or, without one, the session's; both are the Construct string here. No case in `glasshouse-site.ts` opens a WebSocket |
| Service worker | yes by construction, not tested | runs on the partition's session, whose default is the Construct string |
| `Sec-CH-UA` client hints | no `Construct` brand (asserted by the same test) | Studio reads only `User-Agent`, so this does not matter |

Two limits that are Construct's by design, not gaps: only the **Glasshouse
panel** sends the token — Construct's link panel and its own app window do
not (`panelUserAgent` without the suffix, `app/src/link-panel.ts`) — so the
portal must be opened in the Glasshouse panel (`CONSTRUCT_GLASSHOUSE_URL`
start address or the panel's address bar). And Construct's mobile app has its
own WebView User-Agent (`mobile/feature/glasshouse/.../GlasshouseUserAgent.kt`),
not reviewed here.

### What to change in Construct

Nothing is needed for coverage: session plus page User-Agent covers iframes,
fetch/XHR, workers and, by construction, WebSockets. One thing is worth
adding so the WebSocket case stays true across Electron upgrades:

- `app/tests/glasshouse-site.ts`: accept a WebSocket upgrade on `/ws` and
  record its `user-agent` like the other hits; open `new WebSocket(...)` from
  the page (and from the iframe) in the served HTML.
- `app/tests/glasshouse.spec.ts`: add `/ws` (and `/ws-from-frame`) to the
  expected paths, so the existing loop asserts `Construct/<version>` on the
  handshake.

If such a test ever shows a WebSocket without the token (a Chromium change
that drops the override for WebSockets), the fix in Construct is to stamp the
header per request on the panel's session:
`ses.webRequest.onBeforeSendHeaders((d, cb) => cb({ requestHeaders: { ...d.requestHeaders, 'User-Agent': ses.getUserAgent() } }))`
— Electron's `webRequest` sees WebSocket handshakes (`resourceType`
`webSocket`). Until then that would only duplicate what the session does.

## What is not checked yet

- No run in Construct Browser against a stand with the check on: the
  coverage above is read from Construct's code and tests, the portal side is
  unit-tested only. The whole-Studio switch is checked on the nginx image
  (`scripts/check-construct-gate.sh --live`) and by the backend's unit tests,
  not on a deployed stand.
- Keycloak's sign-in pages (`/auth`) are not gated: they are served by
  Keycloak through its own ingress, not by the portal's nginx.
- The WebSocket row rests on Chromium's behaviour, not on a Construct test.
