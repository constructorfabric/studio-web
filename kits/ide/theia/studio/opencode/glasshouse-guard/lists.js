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

const globMatches = (pattern, text) =>
  new RegExp("^" + pattern.split("*").map((part) => part.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join(".*") + "$").test(text);

/** Studio's MCP server as the agent's configuration names it: its tools reach the agent as `studio_<tool>`. */
export const STUDIO_MCP_TOOL = "studio_";

/**
 * Whether the agent may call `name` under `tools` (absent: no list). Studio's MCP tools (`studio_<tool>`) are
 * given only by `mcp:` entries: `mcp:<glob>` by name, `mcp:@read` and `mcp:@read:<glob>` for the tools that
 * only read, which the relay and Studio's server tell apart (this side sees names only). Every other tool is
 * given by a glob over its name.
 */
export function toolAllowed(tools, name) {
  if (!tools) return true;
  if (name.startsWith(STUDIO_MCP_TOOL)) {
    const tool = name.slice(STUDIO_MCP_TOOL.length);
    return tools.some((entry) => {
      if (entry === "mcp:@read") return true;
      if (entry.startsWith("mcp:@read:")) return globMatches(entry.slice("mcp:@read:".length), tool);
      return entry.startsWith("mcp:") && !entry.startsWith("mcp:@") && globMatches(entry.slice(4), tool);
    });
  }
  return tools.some((entry) => !entry.startsWith("mcp:") && globMatches(entry, name));
}
