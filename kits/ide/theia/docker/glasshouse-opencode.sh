#!/bin/sh
# OpenCode as the Glasshouse IDE starts it (#1303): root-owned, read-only, and
# named by OPENCHAMBER_OPENCODE_PATH in the Glasshouse image.
#
# Where the IDE backend asks for it (STUDIO_OPENCODE_CONFIG_HOME, set under the
# boundary), OpenCode reads its global configuration from that directory, which
# the image prepares and the session's user cannot write, instead of the
# person's ~/.config/opencode, and nothing else points it at another one. Only
# this process gets it, not the IDE's plugin host. Without the variable it runs
# OpenCode as it is.
set -eu
if [ -n "${STUDIO_OPENCODE_CONFIG_HOME:-}" ]; then
  XDG_CONFIG_HOME="$STUDIO_OPENCODE_CONFIG_HOME"
  export XDG_CONFIG_HOME
  unset OPENCODE_CONFIG OPENCODE_CONFIG_DIR OPENCODE_TEST_HOME
fi
exec /opt/openchamber/bin/opencode "$@"
