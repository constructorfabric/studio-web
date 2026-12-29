# syntax=docker/dockerfile:1.7
#
# One fragment of Constructor Learn's frontend (the partner team's frontend
# repository), built and served on its own for the Glasshouse Learn demo (studio-web
# docs/glasshouse/learn-demo.md). A company commits this directory into its
# Learn fork as deploy/glasshouse/. Studio builds it in the project's build
# namespace with rootless BuildKit, from the project's own-build settings
# (studio/project-build.json):
#
#   images: [{ app: preview, name: learn-preview,
#              dockerfile: deploy/glasshouse/Dockerfile, context: ".",
#              build_args: { APP: learner-app },
#              build_secrets: { npmrc: NPMRC } }]
#   chart:  deploy/glasshouse/chart
#
# On one host, scripts/glasshouse/learn-demo-local builds the same file with
# the local Docker.
#
# What it builds, and why both builds: a fragment is not a page. The
# Constructor shell mounts it from /static/fragments/<name>/<version>/; the
# fragment's playground (`build:playground`) is the standalone page that does
# the same -- it reads <version> from its own URL,
# /fragments-playground/<name>/<version>/, and loads the fragment's
# manifest.<version>.json from /static/fragments/<name>/<version>/. So the
# image carries both: the fragment build at that version (FRAGMENT_VERSION)
# and the playground, and nginx serves them at the paths the platform uses.
# Everything else the page asks for -- /api/* and other fragments' /static/ --
# goes to Learn's backend (UPSTREAM_ORIGIN, the company's dev backend), with the
# access token from the `ap_access_token` cookie as a Bearer header, as the
# fragment's Vite dev server does (@constructor/devcert).
#
# Fast repeat builds: pnpm's store is a BuildKit cache mount (`id=learn-pnpm-
# store`), which survives between builds when the project's own build keeps a
# cache claim. `pnpm fetch` reads only the lockfile, so its layer is reused
# while pnpm-lock.yaml is unchanged; the install after it is offline.
#
# Registry: @constructor/* comes from the company's npm mirror, as the
# repository's .npmrc says. A token, when the mirror wants one, comes as the
# BuildKit secret `npmrc` (an npmrc with the `_authToken` line): Studio's own
# build passes it from the project's configuration secret NPMRC
# (studio/project-build.json, `build_secrets`), by hand `--secret
# id=npmrc,src=...`. It is mounted as the build user's ~/.npmrc for `pnpm
# fetch` alone -- the only step that reaches the network -- and is never
# copied into a layer. Optional: without it the mirror is read anonymously.
#
# Source maps: the runtime stage gets none. Every *.map is deleted from the
# output and every sourceMappingURL comment line (an inline data: map
# included) is stripped, and the RUN fails if one is left, because Glasshouse's build protection refuses an image that
# carries either (docs/glasshouse/build-protection.md).
#
# Build by hand:
#   docker buildx build -f deploy/glasshouse/Dockerfile \
#     --build-arg APP=learner-app -t learn-preview .
#   docker run --rm -p 8095:8080 learn-preview
#   -> http://localhost:8095/fragments-playground/learner-app/glasshouse/

# .nvmrc pins 24.22.2; package.json engines ">=24.22.2" with engine-strict.
ARG NODE_VERSION=24.22.2

FROM node:${NODE_VERSION}-bookworm-slim AS build

# The app's directory under apps/ (learner-app, instructor-app, ...).
ARG APP=learner-app
# The fragment's name, the `name` in the app's vite.config.ts: the same as
# APP except instructor-reports (learn-instructor-reports).
ARG FRAGMENT=""
# The version the fragment is built and served as: the playground's URL names
# it. Another version of the same fragment comes from UPSTREAM_ORIGIN, so
# /fragments-playground/<app>/main/ shows what dev runs today, next to ours.
ARG FRAGMENT_VERSION=glasshouse
# 1: run the app's unit tests (vitest --project=unit) before the build.
ARG RUN_TESTS=0
ARG PNPM_VERSION=10.30.2

ENV PNPM_HOME=/pnpm \
    COREPACK_ENABLE_DOWNLOAD_PROMPT=0 \
    HUSKY=0 \
    CI=true
ENV PATH=$PNPM_HOME:$PATH
RUN corepack enable && corepack prepare "pnpm@${PNPM_VERSION}" --activate && pnpm --version

WORKDIR /learn

# The lockfile alone: every package into the store. With the store a cache
# mount, the layer is rebuilt only when the lockfile changes.
COPY pnpm-lock.yaml pnpm-workspace.yaml package.json .npmrc ./
# The npmrc secret, when given, is the user config (/root/.npmrc) of this
# step only; `--store-dir` rather than `pnpm config set`, which would write
# into it.
RUN --mount=type=cache,id=learn-pnpm-store,target=/pnpm/store,sharing=locked \
    --mount=type=secret,id=npmrc,target=/root/.npmrc,required=false \
    pnpm fetch --store-dir /pnpm/store

COPY . .

# Install offline from the store (scripts run: husky is off, HUSKY=0), the
# tests if asked, then both builds of the app. The output is laid out as the
# platform serves it, under /out, with no source map left. No npmrc here: the
# install is offline, and the build's scripts never see the token.
RUN --mount=type=cache,id=learn-pnpm-store,target=/pnpm/store,sharing=locked \
    set -eu; \
    [ -f "apps/$APP/package.json" ] || { echo "build arg APP: no apps/$APP in this repository" >&2; exit 1; }; \
    case "$FRAGMENT_VERSION" in *[!A-Za-z0-9._-]*|'') echo "build arg FRAGMENT_VERSION: letters, digits, '.', '_' and '-' only" >&2; exit 1 ;; esac; \
    fragment="${FRAGMENT:-$APP}"; \
    pnpm install --frozen-lockfile --offline --store-dir /pnpm/store; \
    if [ "$RUN_TESTS" = 1 ]; then pnpm --filter "./apps/$APP" run test:unit; fi; \
    cd "apps/$APP"; \
    FRONT_FRAGMENT_VERSION="$FRAGMENT_VERSION" pnpm run build; \
    pnpm run build:playground; \
    test -f "dist/manifest.$FRAGMENT_VERSION.json" || { echo "the fragment build left no dist/manifest.$FRAGMENT_VERSION.json" >&2; exit 1; }; \
    test -f dist-playground/index.html || { echo "the playground build left no dist-playground/index.html" >&2; exit 1; }; \
    mkdir -p "/out/static/fragments/$fragment" "/out/fragments-playground/$fragment"; \
    cp -a dist "/out/static/fragments/$fragment/$FRAGMENT_VERSION"; \
    cp -a dist-playground "/out/fragments-playground/$fragment/playground"; \
    find /out -type f -name '*.map' -delete; \
    find /out -type f \( -name '*.js' -o -name '*.mjs' -o -name '*.cjs' -o -name '*.css' \) \
      -exec sed -i -E '/^[[:space:]]*(\/\/|\/\*)[#@][[:space:]]*sourceMappingURL=/d' {} +; \
    if find /out -type f -name '*.map' | grep -q . \
       || grep -rlE '^[[:space:]]*(//|/\*)[#@][[:space:]]*sourceMappingURL=' /out --include='*.js' --include='*.mjs' --include='*.cjs' --include='*.css'; then \
      echo "source maps are left in the output (above)" >&2; exit 1; \
    fi; \
    printf 'FRAGMENT=%s\nFRAGMENT_VERSION=%s\n' "$fragment" "$FRAGMENT_VERSION" > /out/build.env

FROM nginxinc/nginx-unprivileged:1.29-alpine

# Learn's backend: /api/* and the fragments this image does not carry. A
# placeholder: the chart's `upstreamOrigin` (the binding) sets the real one.
ENV UPSTREAM_ORIGIN=https://dev.example.com \
    NGINX_ENTRYPOINT_LOCAL_RESOLVERS=1

COPY --from=build --chown=101:101 /out /usr/share/nginx/html
# 0755, not 0644: COPY --chmod gives the directories it creates the same mode,
# and nginx (uid 101) cannot enter a 0644 directory: the templates were never
# rendered and /_signin/ answered 403.
COPY --chmod=0755 deploy/glasshouse/nginx/default.conf.template deploy/glasshouse/nginx/learn-upstream.inc.template /etc/nginx/templates/
COPY --chmod=0755 deploy/glasshouse/nginx/signin.html /usr/share/nginx/html/fragments-playground/_signin/index.html
COPY --chmod=0755 deploy/glasshouse/nginx/18-learn-preview.envsh /docker-entrypoint.d/18-learn-preview.envsh

EXPOSE 8080
USER 101
