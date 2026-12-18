# Runtime image for the Studio frontend.
# dist/ is built in CI (release.yml, frontend-dist job) before `docker build`.
# nginx-unprivileged: runs as uid 101 and listens on 8080 — compatible with
# k8s runAsNonRoot pod security (plain nginx needs root for port 80).
FROM nginxinc/nginx-unprivileged:1.31-alpine@sha256:b5047b9b76845eac124358373c6852377c52e4b05834a47647e955dd91cb8f1e

# Template (not a literal conf): the entrypoint's envsubst renders it with
# BACKEND_HOST (through 15-backend-upstream.envsh) at start, so one image serves compose and k8s alike.
COPY nginx.conf.template /etc/nginx/templates/default.conf.template
ENV BACKEND_HOST=studio-backend:8090
COPY dist/ /usr/share/nginx/html/
# Runtime env injection: regenerates env.js from STUDIO_* vars at start
# (the entrypoint executes /docker-entrypoint.d/*.sh before serving).
COPY docker/10-runtime-env.sh /docker-entrypoint.d/10-runtime-env.sh
# Sourced by the entrypoint before the template is rendered: the backend's
# resolver and absolute name (see nginx.conf.template).
COPY docker/15-backend-upstream.envsh /docker-entrypoint.d/15-backend-upstream.envsh
# Sourced likewise: the Construct Browser gate (STUDIO_REQUIRES_CONSTRUCT) and
# the page it answers with (docker/16-construct-gate.envsh).
COPY docker/16-construct-gate.envsh /docker-entrypoint.d/16-construct-gate.envsh
COPY docker/construct-browser.html /usr/share/nginx/html/construct-browser.html
USER root
# apk upgrade: the nginx image lags Alpine's security fixes (brotli-libs in
# 1.31-alpine), and the CI image scan fails on a fixed CRITICAL.
RUN apk upgrade --no-cache \
 && chmod +x /docker-entrypoint.d/10-runtime-env.sh /docker-entrypoint.d/15-backend-upstream.envsh \
    /docker-entrypoint.d/16-construct-gate.envsh \
 && touch /usr/share/nginx/html/env.js \
 && chown 101:101 /usr/share/nginx/html/env.js
# The portal's build, served as /version.json (nginx.conf.template) and read
# by About this Studio: the commit, the branch or tag and the build time CI
# passes (studio-delivery.yml). Without them it says null. Last, so a new
# commit rebuilds only this layer.
ARG STUDIO_BUILD_COMMIT=""
ARG STUDIO_BUILD_REF=""
ARG STUDIO_BUILD_TIME=""
LABEL org.opencontainers.image.revision="${STUDIO_BUILD_COMMIT}"
COPY docker/version-json.sh /tmp/version-json.sh
RUN sh /tmp/version-json.sh /usr/share/nginx/html/version.json && rm /tmp/version-json.sh
USER 101

EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=3s --retries=5 \
  CMD wget -q --spider http://127.0.0.1:8080/ || exit 1
