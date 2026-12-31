# Constructor Studio — custom Keycloak image.
# The image contains only the optimized Keycloak runtime. Environment realms
# and every credential are supplied at runtime; a public image must never carry
# a usable bootstrap realm or client secret.
# 26.8.4: 26.7.5 bundled brotli4j 1.23.0 (GHSA-x524-jrqf-vwq6, CRITICAL, an
# out-of-bounds write in its Brotli decoder); 26.8 no longer ships brotli4j.
ARG KEYCLOAK_IMAGE=quay.io/keycloak/keycloak:26.8.4@sha256:d6fa62cdbf02f731d58ecc23d26dc90d3696a7bd839d6452189ad19b454bb165

# ---- Constructor Studio authentication provider ----
FROM maven:3.9.11-eclipse-temurin-21@sha256:6fdc855a6ed81d288ca7ca37ac6ff5e9308b612485c0801d70b25a858c83d237 AS extension-builder
WORKDIR /build
COPY extensions/github-org-authenticator/pom.xml ./pom.xml
RUN mvn --batch-mode dependency:go-offline
COPY extensions/github-org-authenticator/src ./src
RUN mvn --batch-mode verify

# ---- optimized build stage ----
FROM ${KEYCLOAK_IMAGE} AS builder
ENV KC_DB=postgres
ENV KC_HEALTH_ENABLED=true
ENV KC_METRICS_ENABLED=true
# Sign-ins as a metric: keycloak_user_events_total{realm, event, error} on the
# management port's /metrics (scraped by deploy/observability/alloy-metrics).
# Set at build time with the other metrics option, since the server starts
# --optimized; the deployment repeats it so the two cannot drift silently.
# The default tag set (realm) keeps cardinality to one series per event/error.
ENV KC_EVENT_METRICS_USER_ENABLED=true
ENV KC_VAULT=file
ENV KC_HTTP_RELATIVE_PATH=/auth
ENV KC_HTTP_MANAGEMENT_RELATIVE_PATH=/
COPY --from=extension-builder \
  /build/target/github-org-authenticator-1.0.0.jar \
  /opt/keycloak/providers/github-org-authenticator.jar
RUN /opt/keycloak/bin/kc.sh build

# ---- RPM upgrades ----
# The Keycloak image is ubi9-micro: no package manager, and its RPMs lag the
# release (26.7.5 shipped ca-certificates and java-21-openjdk-headless with
# fixed CRITICAL CVEs). Upgrade them into a copy of the base root from a full
# UBI 9, the way Keycloak's docs add RPMs, so the rpmdb the scanner reads moves
# along with the files.
FROM registry.access.redhat.com/ubi9/ubi@sha256:7e9e550cff08de263c70e4808b5d93d3cc9efd371e23e5ef2700919896696609 AS rpm-upgrade
COPY --from=builder / /mnt/rootfs/
RUN dnf --installroot=/mnt/rootfs --releasever=9 \
      --setopt=install_weak_deps=false --nodocs -y \
      upgrade ca-certificates java-21-openjdk-headless \
    && dnf --installroot=/mnt/rootfs clean all \
    && rm -rf /mnt/rootfs/var/cache/dnf /mnt/rootfs/var/log/dnf*

# ---- runtime stage ----
# FROM scratch with the upgraded root as one layer: COPYing it over the base
# would ship every file twice. The base image's config is restated below.
FROM scratch
COPY --from=rpm-upgrade /mnt/rootfs/ /
ENV PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    LANG=en_US.UTF-8 \
    KC_RUN_IN_CONTAINER=true
USER 1000
EXPOSE 8080 8443 9000
# Files-plaintext vault: secrets live in files at KC_VAULT_DIR (mounted Secret),
# referenced by the runtime realm mounted by the deployment.
ENV KC_VAULT=file
ENV KC_VAULT_DIR=/opt/keycloak/data/vault
# The realm JSON, hostname, proxy, DB connection and bootstrap admin are all
# supplied at runtime by the Helm chart and existing Kubernetes Secrets.
ENTRYPOINT ["/opt/keycloak/bin/kc.sh"]
CMD ["start", "--optimized", "--import-realm"]
