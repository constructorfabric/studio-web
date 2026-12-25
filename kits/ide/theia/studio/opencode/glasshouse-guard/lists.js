// The guard's lists, never wider than the policy the session was launched with
// (#1303). Kept out of index.js, whose exports OpenCode reads as the plugin.

const stringList = (value) => Array.isArray(value) ? value.filter((item) => typeof item === "string" && item.trim() !== "").map((item) => item.trim()) : undefined;

/** The policy the session was launched with, when it is one (not `off`, not unreadable). */
export function launchPolicy(raw) {
  const text = typeof raw === "string" ? raw.trim() : "";
  if (!text.startsWith("{")) return undefined;
  try {
    const value = JSON.parse(text);
    return value && typeof value === "object" && !Array.isArray(value) ? value : undefined;
  } catch {
    return undefined;
  }
}

/**
 * The guard's lists: the options, never wider than the launch's policy.
 * `loosened` says the options tried to widen it.
 */
export function effectiveLists(options, launch) {
  const shell = stringList(options.shellAllow) ?? [];
  const paths = stringList(options.protectedPaths) ?? [];
  const tools = stringList(options.tools);
  if (!launch) return { shellAllow: shell, protectedPaths: paths, tools, loosened: false };
  let loosened = false;
  const launchShell = stringList(launch.shellAllow) ?? [];
  const shellAllow = shell.filter((entry) => launchShell.includes(entry) || !(loosened = true));
  const protectedPaths = [...paths];
  for (const path of stringList(launch.protectedPaths) ?? []) {
    if (!protectedPaths.includes(path)) {
      protectedPaths.push(path);
      loosened = true;
    }
  }
  const launchTools = stringList(launch.tools);
  let kept = tools;
  if (launchTools) {
    if (!tools) {
      kept = launchTools;
      loosened = true;
    } else {
      kept = tools.filter((entry) => launchTools.includes(entry) || !(loosened = true));
    }
  }
  return { shellAllow, protectedPaths, tools: kept, loosened };
}
