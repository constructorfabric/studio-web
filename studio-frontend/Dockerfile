# Runtime image for the Studio frontend.
# dist/ is built in CI (release.yml, frontend-dist job) before `docker build`.
# nginx-unprivileged: runs as uid 101 and listens on 8080 — compatible with
# k8s runAsNonRoot pod security (plain nginx needs root for port 80).
# Mainline, -slim: nginx.conf.template loads no module, and on 2026-12-03 the
# stable image (1.30-alpine) still shipped nginx 1.30.6 with critical CVEs fixed
# in 1.30.7. Move Dockerfile.src with it.
FROM nginxinc/nginx-unprivileged:1.31-alpine-slim@sha256:a8cb0f33d51fa107c96fd2bd3a71aaf564ec131e9d2bdf8700944f0ed8b170d7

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
USER root
RUN chmod +x /docker-entrypoint.d/10-runtime-env.sh /docker-entrypoint.d/15-backend-upstream.envsh \
 && touch /usr/share/nginx/html/env.js \
 && chown 101:101 /usr/share/nginx/html/env.js
USER 101

EXPOSE 8080
HEALTHCHECK --interval=10s --timeout=3s --retries=5 \
  CMD wget -q --spider http://127.0.0.1:8080/ || exit 1
