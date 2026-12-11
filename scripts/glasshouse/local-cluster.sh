#!/usr/bin/env bash
# A local Kubernetes for the compose Studio stand, so the Glasshouse demo runs
# on one machine through the same code path as in the cluster: Studio builds
# in a Kubernetes Job (rootless BuildKit) and deploys with helm through an
# environment of kind `kubernetes` (docs/glasshouse/run.md "Local").
#
#   bash scripts/glasshouse/local-cluster.sh up        # cluster, registry, ingress, bootstrap
#   bash scripts/glasshouse/local-cluster.sh status
#   bash scripts/glasshouse/local-cluster.sh kubeconfig   # the deployer's kubeconfig (Studio's connection)
#   bash scripts/glasshouse/local-cluster.sh down      # delete the cluster and the registry
#   bash scripts/glasshouse/local-cluster.sh gitea up|status|down [--purge]
#                                                      # the company's Git alone (up runs it too)
#
# What `up` makes (idempotent; run it again after a reboot or a change):
#   * kind cluster `glasshouse` (one node, pinned kind and node image), its
#     kubeconfig in $STATE/kubeconfig -- never ~/.kube/config, so no other
#     context (webstudio) is touched;
#   * registry container `kind-registry` (anonymous, plain http) on the kind
#     network as kind-registry:5000 (what builds push to, nodes pull from and
#     the backend reads) and on the host as localhost:5001; every node's
#     containerd reaches it over http (the kind local-registry pattern);
#   * traefik (ingress class `traefik`, the demo chart's) on NodePort 30080,
#     published on the host as 127.0.0.1:$INGRESS_PORT (default 8088):
#     http://<host>.localhost:8088/ reaches an Ingress for <host>.localhost;
#   * deploy/k8s/studio-environments/bootstrap.yaml (the deployer's RBAC and
#     admission policy), and the deployer's kubeconfig in
#     $STATE/deployer.kubeconfig, whose server is the control-plane container
#     (https://glasshouse-control-plane:6443), reachable from the compose
#     backend once it joins the `kind` network;
#   * the stand's BuildKit and builder images (the pinned ones plus the plain-
#     http registry setting, scripts/glasshouse/local/), pushed to the local
#     registry by digest;
#   * Gitea, the installation's Git (the "company main" repositories a vendor
#     snapshot lands in, docs/glasshouse-plan.md "Decision: Studio does not
#     host Git"): container `glasshouse-gitea` (pinned rootless image, data in
#     the docker volumes glasshouse-gitea-data/-config) on the kind network as
#     http://glasshouse-gitea:3000 (the backend and the cluster's pods) and on
#     the host as http://127.0.0.1:$GITEA_PORT (a browser); installed locked,
#     sign-up off, an administrator with a generated password, the
#     organization `glasshouse`, and an access token for Studio's connection,
#     all in $STATE/gitea.env (mode 600; nothing secret is printed). Plain
#     http: STUDIO_PLAIN_HTTP_GIT_HOSTS lets a `gitea` connection name exactly
#     that address on this stand (connectors/url_guard.rs);
#   * $STATE/stand.env: the variables docker-compose.glasshouse-local.yml and
#     local-setup.sh read.
#
# Why kind: it is the one local Kubernetes whose documented patterns are
# exactly what Studio needs here -- a local registry on the cluster's docker
# network, and `kind get kubeconfig --internal` (an API server address other
# containers on that network reach, inside the certificate's names). Its
# default StorageClass (`standard`, local-path) makes world-writable host
# directories, so the build cache claim is writable by uid 1000 without
# fsGroup, and build.rs's `cache-owner` init container covers it anyway. kind
# enforces no Pod Security admission (no AdmissionConfiguration), so the
# build namespace is effectively PSA `privileged`, which rootless BuildKit
# (seccomp/AppArmor Unconfined) needs. Docker Desktop's built-in Kubernetes
# would do too, but its API server address and registry wiring are not
# scriptable from here.
#
# Needs: docker, kubectl, helm on the host. kind is downloaded (pinned) into
# $STATE/bin when it is not on the PATH at the pinned version.
#
# Environment:
#   GLASSHOUSE_CLUSTER        cluster name (default glasshouse)
#   GLASSHOUSE_LOCAL_STATE    state directory (default ~/.glasshouse-local)
#   GLASSHOUSE_INGRESS_PORT   host port of the ingress (default 8088)
#   GLASSHOUSE_REGISTRY_PORT  host port of the registry (default 5001)
#   GLASSHOUSE_BUILDER_BASE   the builder image the stand's is made from
#                             (default ghcr.io/andrejk666/studio-web/studio-builder:edge;
#                             or a local `docker build --target builder -f
#                             studio-backend/Dockerfile studio-backend`)
#   GLASSHOUSE_SKIP_IMAGES=1  do not (re)make the stand's BuildKit/builder images
#   GLASSHOUSE_GITEA_PORT     host port of Gitea (default 3300)
#   GLASSHOUSE_SKIP_GITEA=1   `up` leaves Gitea alone
set -euo pipefail

# Git Bash: paths handed to Windows programs (kubectl.exe, helm.exe, docker)
# as C:/..., which both sides read ...
winpath() { if command -v cygpath >/dev/null 2>&1; then cygpath -m "$1"; else printf '%s' "$1"; fi; }
# ... and /etc/... inside a node never rewritten into C:/...
dexec() { MSYS_NO_PATHCONV=1 docker exec "$@"; }

HERE=$(winpath "$(cd "$(dirname "$0")" && pwd)")
ROOT=$(winpath "$(cd "$(dirname "$0")/../.." && pwd)")

CLUSTER=${GLASSHOUSE_CLUSTER:-glasshouse}
STATE=$(winpath "${GLASSHOUSE_LOCAL_STATE:-$HOME/.glasshouse-local}")
INGRESS_PORT=${GLASSHOUSE_INGRESS_PORT:-8088}
REGISTRY_PORT=${GLASSHOUSE_REGISTRY_PORT:-5001}
BUILDER_BASE=${GLASSHOUSE_BUILDER_BASE:-ghcr.io/andrejk666/studio-web/studio-builder:edge}

# Pinned. kind v0.33.0 (2026-08-26) and the node image its release names.
KIND_VERSION=v0.33.0
NODE_IMAGE=kindest/node:v1.36.4@sha256:099e049362a1526b2db71494e1947aae99bd16290d7c895f2b7ea312e3cbfaed
REGISTRY_IMAGE=registry:3.1.2@sha256:82f6ff4a7f982960c8aa51617fea3aabc485df6e55cce80d22deb1de36f1bc3c
TRAEFIK_CHART_VERSION=42.4.0
# The BuildKit build.rs runs by default (STUDIO_BUILDKIT_IMAGE unset).
BUILDKIT_BASE=moby/buildkit:v0.20.0-rootless@sha256:fb1eebae6d812e6ac49e95e23155120b7242b790588081404693ddac32385328

# Gitea 28.4.0, rootless (runs as uid 1000, no s6, no ssh server needed).
GITEA_IMAGE=gitea/gitea:28.4.0-rootless@sha256:15ab7fadb44981a2b781f40c712cad07066197f395100ea1c6326e14e5bb073a
GITEA_PORT=${GLASSHOUSE_GITEA_PORT:-3300}
GITEA_NAME=glasshouse-gitea
GITEA_IN=$GITEA_NAME:3000             # the name the backend and the cluster's pods use
GITEA_HOST=127.0.0.1:$GITEA_PORT      # the same Gitea from the host
GITEA_ORG=glasshouse
GITEA_ADMIN=glasshouse-admin
GITEA_ENV=$STATE/gitea.env

REGISTRY_NAME=kind-registry
REGISTRY_IN=kind-registry:5000          # the name everything in the cluster and the backend use
REGISTRY_HOST=localhost:$REGISTRY_PORT  # the same registry from the host
KIND_NETWORK=kind
CONTROL_PLANE=$CLUSTER-control-plane
SERVER_IN=https://$CONTROL_PLANE:6443
CTX=kind-$CLUSTER
KCFG=$STATE/kubeconfig
DEPLOYER_KCFG=$STATE/deployer.kubeconfig
STAND_ENV=$STATE/stand.env

K=(kubectl --kubeconfig "$KCFG" --context "$CTX")
# helm keeps its own repository list here: --repo still reads the user's
# repositories.yaml, and one stale entry there (a repo never updated) fails it.
H=(env HELM_REPOSITORY_CONFIG="$STATE/helm/repositories.yaml" HELM_REPOSITORY_CACHE="$STATE/helm/cache"
  helm --kubeconfig "$KCFG" --kube-context "$CTX")

say() { printf '\n== %s\n' "$*"; }
die() { printf 'local-cluster: %s\n' "$*" >&2; exit 1; }

need() { command -v "$1" >/dev/null 2>&1 || die "$1 is not on the PATH"; }

# kind at the pinned version: the PATH's, else downloaded into $STATE/bin.
KIND=kind
ensure_kind() {
  if command -v kind >/dev/null 2>&1 && kind version 2>/dev/null | grep -q "kind $KIND_VERSION "; then
    KIND=kind; return
  fi
  local os arch ext="" bin
  case "$(uname -s)" in
    Linux) os=linux ;; Darwin) os=darwin ;; MINGW* | MSYS* | CYGWIN*) os=windows; ext=.exe ;;
    *) die "unknown OS $(uname -s)" ;;
  esac
  case "$(uname -m)" in x86_64 | amd64) arch=amd64 ;; arm64 | aarch64) arch=arm64 ;; *) die "unknown arch $(uname -m)" ;; esac
  bin=$STATE/bin/kind-$KIND_VERSION$ext
  if [ ! -x "$bin" ]; then
    mkdir -p "$STATE/bin"
    local url=https://github.com/kubernetes-sigs/kind/releases/download/$KIND_VERSION/kind-$os-$arch
    say "downloading kind $KIND_VERSION ($os/$arch)"
    curl -fsSL -o "$bin.part" "$url"
    local want got
    want=$(curl -fsSL "$url.sha256sum" | awk '{print $1}')
    got=$(sha256sum "$bin.part" | awk '{print $1}')
    if [ -z "$want" ] || [ "$want" != "$got" ]; then rm -f "$bin.part"; die "kind checksum does not match ($got, want $want)"; fi
    mv "$bin.part" "$bin"; chmod +x "$bin"
  fi
  KIND=$bin
}

cluster_exists() { "$KIND" get clusters 2>/dev/null | grep -qx "$CLUSTER"; }

kind_config() {
  cat <<EOF
kind: Cluster
apiVersion: kind.x-k8s.io/v1alpha4
name: $CLUSTER
containerdConfigPatches:
  - |-
    [plugins."io.containerd.grpc.v1.cri".registry]
      config_path = "/etc/containerd/certs.d"
nodes:
  - role: control-plane
    image: $NODE_IMAGE
    extraPortMappings:
      # traefik's web entrypoint (NodePort) -> the demo URLs on the host.
      - containerPort: 30080
        hostPort: $INGRESS_PORT
        listenAddress: 127.0.0.1
        protocol: TCP
EOF
}

up_registry() {
  say "registry $REGISTRY_NAME ($REGISTRY_IN in the cluster, $REGISTRY_HOST on the host)"
  if [ "$(docker inspect -f '{{.State.Running}}' "$REGISTRY_NAME" 2>/dev/null || true)" != true ]; then
    docker rm -f "$REGISTRY_NAME" >/dev/null 2>&1 || true
    docker run -d --restart=always --name "$REGISTRY_NAME" \
      -p "127.0.0.1:$REGISTRY_PORT:5000" \
      -e REGISTRY_STORAGE_DELETE_ENABLED=true \
      "$REGISTRY_IMAGE" >/dev/null
  fi
}

up_cluster() {
  if cluster_exists; then
    say "cluster $CLUSTER exists"
  else
    say "creating cluster $CLUSTER ($NODE_IMAGE)"
    kind_config | KUBECONFIG=$KCFG "$KIND" create cluster --config - --wait 120s
  fi
  KUBECONFIG=$KCFG "$KIND" export kubeconfig --name "$CLUSTER" >/dev/null 2>&1 || \
    "$KIND" get kubeconfig --name "$CLUSTER" >"$KCFG"
  # The registry on the cluster's network, as kind-registry.
  if [ "$(docker inspect -f "{{json .NetworkSettings.Networks.$KIND_NETWORK}}" "$REGISTRY_NAME")" = null ]; then
    docker network connect "$KIND_NETWORK" "$REGISTRY_NAME"
  fi
  # Every node's containerd pulls both names over plain http.
  local node dir
  for node in $("$KIND" get nodes --name "$CLUSTER"); do
    for dir in "$REGISTRY_IN" "$REGISTRY_HOST"; do
      dexec "$node" mkdir -p "/etc/containerd/certs.d/$dir"
      printf '[host."http://%s"]\n' "$REGISTRY_IN" | dexec -i "$node" cp /dev/stdin "/etc/containerd/certs.d/$dir/hosts.toml"
    done
  done
  # KEP-1755: where tools find the cluster's local registry.
  "${K[@]}" apply -f - >/dev/null <<EOF
apiVersion: v1
kind: ConfigMap
metadata:
  name: local-registry-hosting
  namespace: kube-public
data:
  localRegistryHosting.v1: |
    host: "$REGISTRY_HOST"
    hostFromContainerRuntime: "$REGISTRY_IN"
    hostFromClusterNetwork: "$REGISTRY_IN"
    help: "https://kind.sigs.k8s.io/docs/user/local-registry/"
EOF
}

up_ingress() {
  say "traefik $TRAEFIK_CHART_VERSION (class traefik) on 127.0.0.1:$INGRESS_PORT"
  "${H[@]}" upgrade --install traefik traefik \
    --repo https://traefik.github.io/charts --version "$TRAEFIK_CHART_VERSION" \
    --namespace traefik --create-namespace --wait --timeout 5m \
    --set service.spec.type=NodePort \
    --set ports.web.nodePort=30080 \
    --set ports.websecure.expose.default=false \
    --set ingressClass.enabled=true \
    --set ingressClass.isDefaultClass=true \
    --set ingressClass.name=traefik \
    --set resources.requests.cpu=50m --set resources.requests.memory=64Mi >/dev/null
}

check_storage() {
  say "storage"
  local default
  default=$("${K[@]}" get storageclass -o jsonpath='{range .items[?(@.metadata.annotations.storageclass\.kubernetes\.io/is-default-class=="true")]}{.metadata.name}{end}')
  [ -n "$default" ] || die "the cluster has no default StorageClass"
  echo "default StorageClass: $default (local-path: world-writable directories; build.rs's cache-owner hands the cache to uid 1000 anyway)"
}

up_bootstrap() {
  say "Studio's deployer (deploy/k8s/studio-environments/bootstrap.yaml)"
  "${K[@]}" apply -f "$ROOT/deploy/k8s/studio-environments/bootstrap.yaml" >/dev/null
  local token="" _
  for _ in $(seq 1 30); do
    token=$("${K[@]}" -n studio-environments get secret deployer-token -o jsonpath='{.data.token}' 2>/dev/null || true)
    [ -n "$token" ] && break
    sleep 2
  done
  [ -n "$token" ] || die "the deployer's token was not issued"
  token=$(printf '%s' "$token" | base64 -d)
  local ca
  ca=$("${K[@]}" config view --raw --minify -o jsonpath='{.clusters[0].cluster.certificate-authority-data}')
  umask 077
  cat >"$DEPLOYER_KCFG" <<EOF
apiVersion: v1
kind: Config
clusters:
  - name: $CLUSTER
    cluster:
      server: $SERVER_IN
      certificate-authority-data: $ca
users:
  - name: deployer
    user:
      token: $token
contexts:
  - name: $CLUSTER
    context:
      cluster: $CLUSTER
      user: deployer
current-context: $CLUSTER
EOF
  echo "deployer kubeconfig: $DEPLOYER_KCFG (server $SERVER_IN)"
}

# FROM <base> plus the plain-http setting; pushed to the local registry; the
# digest reference as the cluster names it.
make_image() {
  local name=$1 dockerfile=$2 tag="$REGISTRY_HOST/studio/$1:local" ref
  printf '%s\n' "$dockerfile" | docker build -q -t "$tag" -f - "$HERE/local" >/dev/null
  docker push -q "$tag" >/dev/null
  ref=$(docker inspect -f '{{range .RepoDigests}}{{println .}}{{end}}' "$tag" | grep "^$REGISTRY_HOST/studio/$name@" | head -1)
  [ -n "$ref" ] || die "no digest for $tag"
  printf '%s\n' "${ref/#$REGISTRY_HOST/$REGISTRY_IN}"
}

up_images() {
  if [ "${GLASSHOUSE_SKIP_IMAGES:-}" = 1 ] && [ -f "$STAND_ENV" ]; then
    say "images: kept (GLASSHOUSE_SKIP_IMAGES=1)"
    BUILDKIT_REF=$(sed -n 's/^STUDIO_BUILDKIT_IMAGE=//p' "$STAND_ENV")
    BUILDER_REF=$(sed -n 's/^STUDIO_BUILDER_IMAGE=//p' "$STAND_ENV")
    return
  fi
  say "the stand's BuildKit image ($BUILDKIT_BASE + buildkitd.toml)"
  BUILDKIT_REF=$(make_image buildkit "FROM $BUILDKIT_BASE
COPY --chown=1000:1000 buildkitd.toml /home/user/.config/buildkit/buildkitd.toml")
  echo "$BUILDKIT_REF"
  say "the stand's builder image ($BUILDER_BASE + helm --plain-http for $REGISTRY_IN)"
  docker image inspect "$BUILDER_BASE" >/dev/null 2>&1 || docker pull -q "$BUILDER_BASE" >/dev/null || \
    die "cannot pull $BUILDER_BASE: docker login ghcr.io, or build one (docker build --target builder -f studio-backend/Dockerfile -t studio-builder:local studio-backend) and set GLASSHOUSE_BUILDER_BASE=studio-builder:local"
  local user
  user=$(docker image inspect -f '{{.Config.User}}' "$BUILDER_BASE")
  BUILDER_REF=$(make_image studio-builder "FROM $BUILDER_BASE
USER 0
RUN real=\$(command -v helm) && mv \"\$real\" /usr/local/bin/helm.real
COPY --chmod=0755 helm-plain-http /usr/local/bin/helm
USER ${user:-1000}")
  echo "$BUILDER_REF"
}

# --- Gitea: the installation's Git -------------------------------------------

gitea_api() { # METHOD PATH [BODY]: the body; fails on a non-2xx answer
  local args=(-fsS -X "$1" -H "Authorization: token $GITEA_TOKEN" -H 'accept: application/json')
  [ -n "${3:-}" ] && args+=(-H 'content-type: application/json' --data-binary "$3")
  curl "${args[@]}" "http://$GITEA_HOST/api/v1$2"
}

gitea_cli() { dexec -u 1000 "$GITEA_NAME" gitea "$@"; }

random_secret() { head -c 32 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | head -c 32; }

up_gitea() {
  say "Gitea $GITEA_NAME (http://$GITEA_IN in the cluster, http://$GITEA_HOST on the host)"
  docker network inspect "$KIND_NETWORK" >/dev/null 2>&1 || die "no docker network $KIND_NETWORK: run 'up' first"
  if [ "$(docker inspect -f '{{.State.Running}}' "$GITEA_NAME" 2>/dev/null || true)" != true ]; then
    docker rm -f "$GITEA_NAME" >/dev/null 2>&1 || true
    # Locked install on SQLite; ROOT_URL is the host's address (a browser's
    # links), while Studio builds its clone URLs from its connection's own
    # address, http://$GITEA_IN.
    docker run -d --restart=always --name "$GITEA_NAME" --network "$KIND_NETWORK" \
      -p "$GITEA_HOST:3000" \
      -v glasshouse-gitea-data:/var/lib/gitea -v glasshouse-gitea-config:/etc/gitea \
      -e GITEA__security__INSTALL_LOCK=true \
      -e GITEA__database__DB_TYPE=sqlite3 \
      -e GITEA__server__HTTP_PORT=3000 \
      -e "GITEA__server__ROOT_URL=http://$GITEA_HOST/" \
      -e GITEA__server__DISABLE_SSH=true \
      -e GITEA__server__START_SSH_SERVER=false \
      -e GITEA__service__DISABLE_REGISTRATION=true \
      -e GITEA__service__REQUIRE_SIGNIN_VIEW=true \
      -e GITEA__repository__DEFAULT_BRANCH=main \
      -e GITEA__log__LEVEL=Warn \
      "$GITEA_IMAGE" >/dev/null
  fi
  local _
  for _ in $(seq 1 60); do
    curl -fsS "http://$GITEA_HOST/api/healthz" >/dev/null 2>&1 && break
    sleep 2
  done
  curl -fsS "http://$GITEA_HOST/api/healthz" >/dev/null || die "Gitea does not answer on $GITEA_HOST (docker logs $GITEA_NAME)"

  # What an earlier `up` wrote, when its token still answers.
  GITEA_TOKEN=""
  local password=""
  if [ -f "$GITEA_ENV" ]; then
    GITEA_TOKEN=$(sed -n 's/^GITEA_TOKEN=//p' "$GITEA_ENV")
    password=$(sed -n 's/^GITEA_ADMIN_PASSWORD=//p' "$GITEA_ENV")
    if [ -n "$GITEA_TOKEN" ] && ! gitea_api GET /user >/dev/null 2>&1; then
      echo "the token in $GITEA_ENV no longer answers: making a new one"
      GITEA_TOKEN=""
    fi
  fi
  if [ -z "$GITEA_TOKEN" ]; then
    [ -n "$password" ] || password=$(random_secret)
    if gitea_cli admin user list --admin 2>/dev/null | awk 'NR > 1 {print $2}' | grep -qx "$GITEA_ADMIN"; then
      # Its password is no longer known here: set the one written below.
      dexec -u 1000 -e "P=$password" "$GITEA_NAME" sh -c \
        "gitea admin user change-password --username '$GITEA_ADMIN' --password \"\$P\" --must-change-password=false" >/dev/null
    else
      dexec -u 1000 -e "P=$password" "$GITEA_NAME" sh -c \
        "gitea admin user create --admin --username '$GITEA_ADMIN' --email '$GITEA_ADMIN@glasshouse.example' --password \"\$P\" --must-change-password=false" >/dev/null
    fi
    # Studio's connection: repositories and organizations, written; whose
    # it is (GET /user). A new name each time, so a lost one is never reused.
    GITEA_TOKEN=$(gitea_cli admin user generate-access-token --username "$GITEA_ADMIN" \
      --token-name "studio-$(date +%Y%m%d%H%M%S)" \
      --scopes write:repository,write:organization,read:user --raw 2>/dev/null | tr -d '\r\n')
    [ -n "$GITEA_TOKEN" ] || die "Gitea made no access token (docker logs $GITEA_NAME)"
  fi
  # The organization the company's repositories live in.
  if ! gitea_api GET "/orgs/$GITEA_ORG" >/dev/null 2>&1; then
    gitea_api POST /orgs "{\"username\":\"$GITEA_ORG\",\"visibility\":\"private\",\"full_name\":\"Glasshouse\"}" >/dev/null
  fi
  umask 077
  cat >"$GITEA_ENV" <<EOF
# Written by scripts/glasshouse/local-cluster.sh (gitea up). Secret: keep it here.
# The installation's Git; local-setup.sh makes the organization's Gitea
# connection from it.
GITEA_URL=http://$GITEA_IN
GITEA_HOST_URL=http://$GITEA_HOST
GITEA_ORG=$GITEA_ORG
GITEA_ADMIN_USER=$GITEA_ADMIN
GITEA_ADMIN_PASSWORD=$password
GITEA_TOKEN=$GITEA_TOKEN
EOF
  echo "Gitea: organization $GITEA_ORG, administrator $GITEA_ADMIN; password and token in $GITEA_ENV"
}

down_gitea() {
  say "removing Gitea $GITEA_NAME"
  docker rm -f "$GITEA_NAME" >/dev/null 2>&1 || true
  if [ "${1:-}" = --purge ]; then
    docker volume rm glasshouse-gitea-data glasshouse-gitea-config >/dev/null 2>&1 || true
    rm -f "$GITEA_ENV"
    echo "its data and $GITEA_ENV are gone"
  else
    echo "its data stays in the volumes glasshouse-gitea-data/-config (gitea down --purge drops them)"
  fi
}

status_gitea() {
  say "gitea"
  docker ps -a --filter "name=^$GITEA_NAME\$" --format '{{.Names}} {{.Status}} {{.Ports}}'
  if curl -fsS -o /dev/null "http://$GITEA_HOST/api/healthz"; then
    echo "Gitea answers on http://$GITEA_HOST (http://$GITEA_IN on the kind network)"
  else
    echo "(Gitea does not answer on $GITEA_HOST)"
  fi
  [ -f "$GITEA_ENV" ] && echo "connection details: $GITEA_ENV"
  return 0
}

write_env() {
  umask 077
  cat >"$STAND_ENV" <<EOF
# Written by scripts/glasshouse/local-cluster.sh up. Source it before
# docker compose (docs/glasshouse/run.md "Local"): set -a; . $STAND_ENV; set +a
GLASSHOUSE_KIND_NETWORK=$KIND_NETWORK
GLASSHOUSE_CLUSTER_SERVER=$SERVER_IN
GLASSHOUSE_DEPLOYER_KUBECONFIG=$DEPLOYER_KCFG
GLASSHOUSE_REGISTRY_URL=http://$REGISTRY_IN
GLASSHOUSE_REGISTRY_PREFIX=$REGISTRY_IN/glasshouse
GLASSHOUSE_INGRESS='http://<host>.localhost:$INGRESS_PORT'
STUDIO_PLAIN_HTTP_REGISTRIES=$REGISTRY_IN
STUDIO_PLAIN_HTTP_GIT_HOSTS=$GITEA_IN
STUDIO_BUILDKIT_IMAGE=$BUILDKIT_REF
STUDIO_BUILDER_IMAGE=$BUILDER_REF
EOF
  say "stand env: $STAND_ENV"
  cat "$STAND_ENV"
}

cmd_up() {
  need docker; need kubectl; need helm; need curl
  mkdir -p "$STATE"
  ensure_kind
  up_registry
  up_cluster
  up_ingress
  check_storage
  up_bootstrap
  up_images
  if [ "${GLASSHOUSE_SKIP_GITEA:-}" != 1 ]; then up_gitea; fi
  write_env
  cat <<EOF

Next (docs/glasshouse/run.md "Local"):
  set -a; . $STAND_ENV; set +a
  docker compose -f docker-compose.yml -f docker-compose.glasshouse-local.yml up -d --build
  STUDIO_TOKEN=... ORG_ID=... bash scripts/glasshouse/local-setup.sh
EOF
}

cmd_status() {
  ensure_kind
  say "registry"
  docker ps --filter "name=^$REGISTRY_NAME\$" --format '{{.Names}} {{.Status}} {{.Ports}}'
  curl -fsS "http://$REGISTRY_HOST/v2/_catalog" || echo "(the registry does not answer on $REGISTRY_HOST)"
  say "cluster"
  if ! cluster_exists; then echo "no cluster $CLUSTER"; return 0; fi
  "${K[@]}" get nodes -o wide
  "${K[@]}" -n traefik get pods
  "${K[@]}" get storageclass
  "${K[@]}" get clusterrole constructor-studio-environments -o jsonpath='{.metadata.labels}{"\n"}'
  "${K[@]}" get ns -l app.kubernetes.io/managed-by=constructor-studio
  say "backend on the kind network?"
  docker network inspect "$KIND_NETWORK" -f '{{range .Containers}}{{.Name}} {{end}}'
  echo
  status_gitea
  [ -f "$STAND_ENV" ] && { say "stand env ($STAND_ENV)"; cat "$STAND_ENV"; }
  return 0
}

cmd_kubeconfig() {
  [ -f "$DEPLOYER_KCFG" ] || die "no $DEPLOYER_KCFG: run 'up' first"
  cat "$DEPLOYER_KCFG"
}

cmd_down() {
  ensure_kind
  if cluster_exists; then
    say "deleting cluster $CLUSTER"
    KUBECONFIG=$KCFG "$KIND" delete cluster --name "$CLUSTER"
  fi
  say "removing registry $REGISTRY_NAME"
  docker rm -f "$REGISTRY_NAME" >/dev/null 2>&1 || true
  down_gitea
  rm -f "$KCFG" "$DEPLOYER_KCFG" "$STAND_ENV"
  echo "the compose stand keeps running; drop docker-compose.glasshouse-local.yml from its -f list (the kind network is gone)"
}

case "${1:-}" in
  up) cmd_up ;;
  status) cmd_status ;;
  kubeconfig) cmd_kubeconfig ;;
  down) cmd_down ;;
  gitea)
    case "${2:-}" in
      up) need docker; need curl; mkdir -p "$STATE"; up_gitea ;;
      status) status_gitea ;;
      down) down_gitea "${3:-}" ;;
      *) die "gitea up | status | down [--purge]" ;;
    esac ;;
  -h | --help | help | "") sed -n '2,74p' "$0" ;;
  *) die "unknown command '$1' (up | status | kubeconfig | down | gitea)" ;;
esac
