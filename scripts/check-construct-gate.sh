#!/usr/bin/env bash
# The portal's Construct Browser gate (STUDIO_REQUIRES_CONSTRUCT,
# studio-frontend/docker/16-construct-gate.envsh), rendered the way the image
# renders it.
#
#   scripts/check-construct-gate.sh          the rendered config, read
#   scripts/check-construct-gate.sh --live   and served by the portal's nginx
#                                            image in a throwaway container,
#                                            asked with a browser's, Construct
#                                            Browser's and wget's User-Agent
#                                            (KEEP=1 leaves the containers)
#
# Off: the rendered config has no trace of the gate. On: a map of the
# User-Agent and a refusal in `location /` only -- /cf/, /studio/ and
# /.well-known/ are not touched (the backend runs its own check).

set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
template="$root/studio-frontend/nginx.conf.template"
envsh="$root/studio-frontend/docker/16-construct-gate.envsh"
page="$root/studio-frontend/docker/construct-browser.html"
image="nginxinc/nginx-unprivileged:1.27-alpine@sha256:65e3e85dbaed8ba248841d9d58a899b6197106c23cb0ff1a132b7bfe0547e4c0"

failures=0
note() { printf '  %-5s %s\n' "$1" "$2"; }
check() { # check <description> <command...>
    local what=$1
    shift
    if "$@"; then note ok "$what"; else note FAIL "$what" >&2; failures=$((failures + 1)); fi
}

# render <value of STUDIO_REQUIRES_CONSTRUCT>: the config the entrypoint writes.
render() {
    (
        export STUDIO_REQUIRES_CONSTRUCT=$1
        # shellcheck source=/dev/null
        . "$envsh" >/dev/null
        export BACKEND_UPSTREAM=127.0.0.1:9 BACKEND_RESOLVER=127.0.0.11
        envsubst '${BACKEND_UPSTREAM} ${BACKEND_RESOLVER} ${CONSTRUCT_GATE_MAP} ${CONSTRUCT_GATE_REFUSE}' <"$template"
    )
}

off=$(render false)
on=$(render true)
unset_=$(render "")

# The `location <prefix> {` block of a config, braces of nested ifs included.
block() {
    awk -v loc="$2" '
        index($0, "location " loc " {") { inside = 1; depth = 0 }
        inside { print; depth += gsub(/{/, "{"); depth -= gsub(/}/, "}"); if (depth == 0) inside = 0 }
    ' <<<"$1"
}

echo "rendered with the switch off"
check "no User-Agent map" bash -c '! grep -q construct_refused <<<"$1"' _ "$off"
check "unset is off" test "$off" = "$unset_"
check "no placeholder left" bash -c '! grep -q "\${CONSTRUCT_GATE" <<<"$1"' _ "$off"

echo "rendered with the switch on"
check "the map names Construct before Mozilla" bash -c \
    'grep -n "Construct/\|Mozilla/" <<<"$1" | head -1 | grep -q Construct' _ "$on"
check "location / refuses with 403 and the page" bash -c \
    'grep -q "error_page 403 /construct-browser.html" <<<"$1" && grep -q "return 403" <<<"$1"' _ "$(block "$on" /)"
for loc in /cf/ /studio/ /cf/studio-events/v1/stream "^~ /.well-known/" "= /construct-browser.html"; do
    check "location $loc is not gated" bash -c '! grep -q construct_refused <<<"$1"' _ "$(block "$on" "$loc")"
done
check "every /auth and /gitea path stays out of this config" bash -c \
    '! grep -qE "location[^{]*/(auth|gitea)" <<<"$1"' _ "$on"
for value in TRUE 1 yes on; do
    check "STUDIO_REQUIRES_CONSTRUCT=$value is on" test "$(render "$value")" = "$on"
done
for value in false 0 no; do
    check "STUDIO_REQUIRES_CONSTRUCT=$value is off" test "$(render "$value")" = "$off"
done

if [ "${1:-}" = "--live" ]; then
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    mkdir -p "$work/html"
    echo '<!doctype html><title>portal</title>' >"$work/html/index.html"
    mkdir -p "$work/html/assets" && echo 'console.log(1)' >"$work/html/assets/app.js"
    cp "$page" "$work/html/construct-browser.html"
    chrome='Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36'
    construct="$chrome Construct/0.4.2"

    for mode in on off; do
        if [ $mode = on ]; then conf=$on; else conf=$off; fi
        printf '%s\n' "$conf" >"$work/default.conf"
        # Copied in, not mounted: a bind mount of a temp path does not survive
        # Git Bash's path rewriting on Windows.
        name="construct-gate-check-$$-$mode"
        docker create --name "$name" "$image" >/dev/null
        docker cp "$work/default.conf" "$name:/etc/nginx/conf.d/default.conf" >/dev/null
        tar -C "$work/html" -cf - . | docker cp - "$name:/usr/share/nginx/html" >/dev/null
        docker start "$name" >/dev/null
        # ask <path> <user agent>: nginx's whole answer, asked inside the container.
        ask() {
            MSYS_NO_PATHCONV=1 docker exec "$name" sh -c \
                'printf "GET %s HTTP/1.0\r\nHost: localhost\r\nUser-Agent: %s\r\n\r\n" "$1" "$2" | nc 127.0.0.1 8080' \
                _ "$1" "$2" 2>/dev/null || true
        }
        status() { ask "$1" "$2" | awk 'NR == 1 { print $2 }'; }
        for _ in 1 2 3 4 5 6 7 8 9 10; do
            [ -n "$(status / Wget)" ] && break
            sleep 0.5
        done
        echo "served with the switch $mode"
        if [ $mode = on ]; then
            check "a browser gets 403 on /" test "$(status / "$chrome")" = 403
            check "a browser gets 403 on an SPA route" test "$(status /projects/42 "$chrome")" = 403
            check "a browser gets 403 on /index.html" test "$(status /index.html "$chrome")" = 403
            check "the 403 is the page" grep -q "Open Studio in Construct Browser" <<<"$(ask / "$chrome")"
            check "a browser gets 403 on the static files too" test "$(status /assets/app.js "$chrome")" = 403
            check "Construct Browser gets the static files" test "$(status /assets/app.js "$construct")" = 200
            check "Construct Browser gets the portal" test "$(status / "$construct")" = 200
            check "Construct Browser gets an SPA route" test "$(status /projects/42 "$construct")" = 200
        else
            check "a browser gets the portal" test "$(status / "$chrome")" = 200
        fi
        check "wget (the image's HEALTHCHECK) gets the portal" test "$(status / Wget)" = 200
        check "kube-probe gets the portal" test "$(status / kube-probe/1.31)" = 200
        check "the page is not served by name" test "$(status /construct-browser.html "$construct")" = 404
        [ -n "${KEEP:-}" ] || docker rm -f "$name" >/dev/null
    done
fi

echo
if [ "$failures" -gt 0 ]; then
    echo "construct gate: $failures check(s) failed" >&2
    exit 1
fi
echo "construct gate: all checks passed"
