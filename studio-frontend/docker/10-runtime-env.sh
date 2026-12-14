#!/bin/sh
# Regenerates /usr/share/nginx/html/env.js from STUDIO_* environment
# variables at container start. nginx:alpine runs every /docker-entrypoint.d
# script before starting nginx — no custom ENTRYPOINT needed.
#
# The generated file sets window.__STUDIO_ENV__ (see src-app/app/config/env.ts): runtime
# values beat the build-time VITE_* fallbacks, so one image serves any
# environment.
set -eu

HTML_DIR="${HTML_DIR:-/usr/share/nginx/html}"

js_escape() {
  # Escape backslashes, double quotes and line breaks for a JS string literal
  # (a raw newline inside the literal would void the whole env.js). Two
  # passes: the joining one quits early on a one-line value (busybox), so the
  # per-line escapes must not wait for it.
  printf '%s' "$1" | sed 's/\\/\\\\/g; s/"/\\"/g; s/\r/\\r/g' | sed ':a;N;$!ba;s/\n/\\n/g'
}

# One `KEY: "value",` line. printf, not echo: busybox's echo would undo the
# escapes, and a `"` in a value would then end the literal early.
js_entry() {
  printf '  %s: "%s",\n' "$1" "$(js_escape "$2")"
}

{
  echo "// Generated at container start by 10-runtime-env.sh — do not edit."
  echo "window.__STUDIO_ENV__ = {"
  [ -n "${STUDIO_OIDC_ISSUER:-}" ]    && js_entry OIDC_ISSUER "$STUDIO_OIDC_ISSUER"
  [ -n "${STUDIO_OIDC_CLIENT_ID:-}" ] && js_entry OIDC_CLIENT_ID "$STUDIO_OIDC_CLIENT_ID"
  [ -n "${STUDIO_DISCORD_URL:-}" ]    && js_entry DISCORD_URL "$STUDIO_DISCORD_URL"
  [ -n "${STUDIO_EDITION:-}" ]       && js_entry EDITION "$STUDIO_EDITION"
  # The backend opens an IDE only in Construct Browser (studio_session/device.rs):
  # the same STUDIO_IDE_REQUIRES_CONSTRUCT, so the portal offers no Open IDE
  # that the backend would refuse. STUDIO_REQUIRES_CONSTRUCT (the whole Studio
  # only in Construct Browser, docker/16-construct-gate.envsh) implies it.
  case "$(printf '%s' "${STUDIO_IDE_REQUIRES_CONSTRUCT:-}" | tr 'A-Z' 'a-z')" in
    ''|false|0) ide_requires_construct="" ;;
    *) ide_requires_construct=1 ;;
  esac
  case "$(printf '%s' "${STUDIO_REQUIRES_CONSTRUCT:-}" | tr 'A-Z' 'a-z' | tr -d ' ')" in
    true|1|yes|on) ide_requires_construct=1 ;;
  esac
  [ -n "$ide_requires_construct" ] && echo "  IDE_REQUIRES_CONSTRUCT: \"true\","
  case "$(printf '%s' "${STUDIO_DEV_OVERLAY:-}" | tr 'A-Z' 'a-z')" in
    true|1|yes|on) echo "  DEV_OVERLAY: \"true\"," ;;
  esac
  # The browser an IDE opens in where the installation requires one, and where
  # to get it: the IDE tab names them to any other browser. Both unset: a
  # neutral wording and no download button. STUDIO_CONSTRUCT_DOWNLOAD_URL is
  # the deprecated name of the address, read when the new one is unset.
  [ -n "${STUDIO_REQUIRED_BROWSER_NAME:-}" ] && js_entry REQUIRED_BROWSER_NAME "$STUDIO_REQUIRED_BROWSER_NAME"
  required_browser_download_url="${STUDIO_REQUIRED_BROWSER_DOWNLOAD_URL:-${STUDIO_CONSTRUCT_DOWNLOAD_URL:-}}"
  [ -n "$required_browser_download_url" ] && js_entry REQUIRED_BROWSER_DOWNLOAD_URL "$required_browser_download_url"
  # The realm brokers the Constructor IdP: any value but empty, false or 0
  # turns the sign-in button on. Compose passes the broker's issuer, which is
  # empty exactly when its keycloak-constructor-idp job switches the broker off.
  case "$(printf '%s' "${STUDIO_CONSTRUCTOR_SIGN_IN:-}" | tr 'A-Z' 'a-z')" in
    ''|false|0) ;;
    *) echo "  CONSTRUCTOR_SIGN_IN: \"true\"," ;;
  esac
  # GitLab likewise (keycloak/GITLAB_SSO.md): compose passes "true" exactly
  # when keycloak-gitlab-idp has a client secret to write the broker with.
  case "$(printf '%s' "${STUDIO_GITLAB_SIGN_IN:-}" | tr 'A-Z' 'a-z')" in
    ''|false|0) ;;
    *) echo "  GITLAB_SIGN_IN: \"true\"," ;;
  esac
  # GitHub is offered unless said off: only false or 0 hides it, for a realm
  # with no `github` broker.
  case "$(printf '%s' "${STUDIO_GITHUB_SIGN_IN:-}" | tr 'A-Z' 'a-z')" in
    false|0) echo "  GITHUB_SIGN_IN: \"false\"," ;;
    true|1) echo "  GITHUB_SIGN_IN: \"true\"," ;;
  esac
  # E-mail and password are offered unless said off: only false or 0 hides
  # them, for a realm with local (password) login off. An explicit true is
  # kept too, so a VITE_PASSWORD_SIGN_IN baked into the image never wins.
  case "$(printf '%s' "${STUDIO_PASSWORD_SIGN_IN:-}" | tr 'A-Z' 'a-z')" in
    false|0) echo "  PASSWORD_SIGN_IN: \"false\"," ;;
    true|1) echo "  PASSWORD_SIGN_IN: \"true\"," ;;
  esac
  # The social brokers the realm has (src-app/app/auth/socialProviders.tsx):
  # comma-separated `provider` or `provider=alias`, `:soon` for one shown
  # switched off, e.g. "google,microsoft=entra,apple:soon".
  # Set but empty is kept: it says "none", over any build-time list.
  [ -n "${STUDIO_SIGN_IN_PROVIDERS+set}" ] && js_entry SIGN_IN_PROVIDERS "$STUDIO_SIGN_IN_PROVIDERS"
  echo "};"
} > "$HTML_DIR/env.js"

echo "[runtime-env] wrote $HTML_DIR/env.js (issuer=${STUDIO_OIDC_ISSUER:-<unset>})"
