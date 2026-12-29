// The Glasshouse guard: an OpenCode 2 server plugin the IDE backend loads
// through the configuration it writes for the agent. It checks every tool call
// in code, after OpenCode's own rules, and says why a call was refused.
//
// Options (from the backend): workspace, audit, relay, shellAllow, protectedPaths,
// and tools: the tools the agent may call (`*` globs over the tool's name; absent,
// no list limits them, #1303). A tool outside it is refused here, in code, whatever
// the agent's own configuration enables.
// With `relay` and the connection's key in STUDIO_OPENCODE_RELAY_KEY, each
// refusal is also reported to the organization's audit through the IDE's
// relay (#1294): codes only, never the command, the path or a file. The
// refusal never waits for it. So is every tool call that ran (ADR-0092 D11,
// #1308): the tool's name, how it ended and the full path of the file it
// worked on, when it names one; never its input otherwise, never its output
// or a file's content. The relay folds them per minute, and a `read` becomes
// the audit's `file.read`.
// The lists are the installation's boundary policy (STUDIO_IDE_BOUNDARY,
// #1146), so nothing here names a language or a build tool.
//
// The options come from a configuration; the launch's STUDIO_IDE_BOUNDARY comes
// from the server and nothing in the session can change it. Where both are there,
// the options never widen the launch's policy (#1303): a command or a tool the
// launch does not list is dropped, a list the launch has cannot be dropped, and
// its protected paths are always kept. A loosening found that way is ignored and
// reported as `policy_override`.
import { appendFileSync, existsSync, readFileSync, realpathSync } from "node:fs";
import { basename, dirname, isAbsolute, relative, resolve, sep } from "node:path";
// Beside this file, not exported from it: OpenCode reads this module's exports as the plugin.
import { effectiveLists, launchPolicy, toolAllowed } from "./lists.js";

const PREFIX = "Glasshouse boundary: ";
const SECRET_ENV = /(KEY|TOKEN|SECRET|PASSWORD|PASSWD|CREDENTIAL)/i;
// Anything that chains, substitutes or redirects turns one allowed command into another.
const SHELL_META = /[;&|`$<>\n\r\\]/;
// A repository's git folder, at any depth (a session's sources sit in folders under the workspace), and the root
// repository Studio's entrypoint retires to .cf-studio/retired-root.git: closed to the agent's tools.
const GIT_FOLDER = /(^|\/)\.git(\/|$)|(^|\/)\.cf-studio\/retired-root\.git(\/|$)/;

const glob = (pattern) => new RegExp("^" + pattern.split("*").map((part) => part.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join(".*") + "$");
// A glob over paths, whose "*" also stands for a line break: a folder's name may hold one. Commands keep `glob`,
// where a line break is not "anything" (`git diff*` must not cover a second command on the next line).
const pathGlob = (pattern) => new RegExp("^" + pattern.split("*").map((part) => part.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join("[\\s\\S]*") + "$");
// The files OpenCode's own rules refuse to read as secret ("*.env", "*.env.*" in boundaryOpenCodeConfig,
// kits/ide/theia/studio/src/common/glasshouse-boundary.ts): the guard closes the same ones, so a search shows none.
const SECRET_FILES = ["*.env", "*.env.*"].map(pathGlob);
// A template of a secret file (`.env.example`) holds no secret by convention: the agent may write it, though reading
// it stays closed, as OpenCode's own rule closes it.
const SECRET_TEMPLATE = pathGlob("*.env.example");

/** The real location of a path that may not exist yet: resolve its nearest existing parent. */
function realTarget(path) {
  let existing = path;
  const tail = [];
  while (!existsSync(existing) && dirname(existing) !== existing) {
    tail.unshift(basename(existing));
    existing = dirname(existing);
  }
  return resolve(realpathSync(existing), ...tail);
}

export default {
  id: "glasshouse-guard",
  async setup(ctx) {
    const options = ctx.options ?? {};
    const workspace = realpathSync(options.workspace || process.cwd());
    const lists = effectiveLists(options, launchPolicy(process.env.STUDIO_IDE_BOUNDARY));
    const allowed = lists.shellAllow;
    const shellAllow = allowed.map(glob);
    const toolsAllowed = lists.tools;
    const toolsText = toolsAllowed === undefined ? undefined : toolsAllowed.length === 0
      ? "no tools are allowed in this workspace"
      : `allowed tools: ${toolsAllowed.slice(0, 40).join(", ")}${toolsAllowed.length > 40 ? ", ..." : ""}`;
    const allowedText = allowed.length === 0
      ? "no shell commands are allowed in this workspace"
      : `allowed: ${allowed.slice(0, 40).join(", ")}${allowed.length > 40 ? ", ..." : ""} ("*" stands for anything)`;
    const protectedPaths = lists.protectedPaths.map(glob);
    const audit = (event) => {
      if (!options.audit) return;
      try {
        appendFileSync(options.audit, JSON.stringify({ time: new Date().toISOString(), source: "agent-guard", ...event }) + "\n");
      } catch {
        // The audit file is a convenience here; the relay keeps its own record.
      }
    };

    /** Tells the organization's audit, through the relay, that a call was refused: codes only. */
    const report = (rule, tool, target) => {
      const key = process.env.STUDIO_OPENCODE_RELAY_KEY;
      if (!options.relay || !key || typeof fetch !== "function") return;
      try {
        fetch(`${options.relay}/audit/refusal`, {
          method: "POST",
          headers: { Authorization: `Bearer ${key}`, "Content-Type": "application/json" },
          body: JSON.stringify({ rule, tool: String(tool).toLowerCase().replace(/[^a-z0-9_.]/g, "_").slice(0, 32) || "tool", target }),
        }).catch(() => {});
      } catch {
        // The audit is told when it can be; the refusal stands either way.
      }
    };

    /** Tells the organization's audit, through the relay, that a tool call ran: its name, status and file path. */
    const reportCall = (tool, status, path) => {
      const key = process.env.STUDIO_OPENCODE_RELAY_KEY;
      if (!options.relay || !key || typeof fetch !== "function") return;
      const name = String(tool ?? "").toLowerCase().slice(0, 32);
      if (!/^[a-z0-9_.]+$/.test(name)) return;
      const ended = status === "completed" || status === "error" ? status : "unknown";
      // The full path, as the workspace resolves it; nothing that is not a path.
      const file = typeof path === "string" && path.length > 0
        ? (isAbsolute(path) ? path : resolve(workspace, path)).slice(0, 1024)
        : undefined;
      try {
        fetch(`${options.relay}/audit/tool`, {
          method: "POST",
          headers: { Authorization: `Bearer ${key}`, "Content-Type": "application/json" },
          body: JSON.stringify(file ? { tool: name, status: ended, path: file } : { tool: name, status: ended }),
        }).catch(() => {});
      } catch {
        // The audit is told when it can be; the call stands either way.
      }
    };

    /** Why a path is off limits for this action ({rule, text}), or undefined when it is fine. */
    const pathProblem = (path, writing) => {
      const target = realTarget(isAbsolute(path) ? path : resolve(workspace, path.replace(/\/\*$/, "")));
      const inside = relative(workspace, target);
      if (inside.startsWith("..") || isAbsolute(inside)) {
        return { rule: "outside_workspace", text: `${path} is outside the workspace. The agent works only inside ${basename(workspace)}.` };
      }
      const name = inside.split(sep).join("/");
      if (SECRET_FILES.some((pattern) => pattern.test(name)) && !(writing && SECRET_TEMPLATE.test(name))) {
        return { rule: "secret_file", text: `${name} may hold secrets and is closed to the agent.` };
      }
      if (GIT_FOLDER.test(name)) {
        return { rule: "git_folder", text: "a repository's git folder is closed to the agent. Use Source Control in the IDE." };
      }
      if (writing && protectedPaths.some((pattern) => pattern.test(name))) {
        return { rule: "protected_path", text: `${name} decides what the agent and the checks may run, so the agent cannot change it. Edit it by hand in the editor.` };
      }
      return undefined;
    };

    if (lists.loosened) {
      audit({ kind: "denied", action: "configuration", reason: "the agent's configuration tried to widen the launch's policy; the launch's applies" });
      report("policy_override", "opencode", "none");
    }

    /**
     * Takes the matches in files closed to the agent (secret files, git folders, outside the workspace) out of a
     * search result, so a search cannot show what reading the file would refuse. The result lists each file as a
     * line ending in ":" with its matches indented under it; the count follows and the agent is told. A file whose
     * path cannot be checked (gone in the meantime) is taken out too. Returns the rules of the files it took out, and
     * how many files it took out (`files`).
     */
    const hideClosedMatches = (result) => {
      const rules = new Set();
      rules.files = 0;
      let removed = 0;
      const filter = (text) => {
        const kept = [];
        let hiding = false;
        for (const line of text.split("\n")) {
          if (/^\S.*:$/.test(line)) {
            let problem;
            // A path the guard cannot check is closed, as reading it would be refused: no rule to report for it.
            try { problem = pathProblem(line.slice(0, -1), false); } catch { problem = { rule: undefined }; }
            hiding = Boolean(problem);
            if (hiding) {
              rules.files++;
              if (problem.rule) rules.add(problem.rule);
              continue;
            }
          } else if (hiding && (line === "" || /^\s/.test(line))) {
            if (/^\s+Line \d+:/.test(line)) removed++;
            continue;
          } else hiding = false;
          kept.push(line);
        }
        return kept.join("\n");
      };
      const each = (change) => {
        if (typeof result.output === "string") result.output = change(result.output);
        if (typeof result.content === "string") result.content = change(result.content);
        else if (Array.isArray(result.content)) {
          for (const part of result.content) if (part && typeof part.text === "string") part.text = change(part.text);
        }
      };
      each(filter);
      if (rules.files === 0) return rules;
      each((text) => text.replace(/^Found (\d+) match(es)?/, (_, count) => {
        const left = Math.max(0, Number(count) - removed);
        return `Found ${left} match${left === 1 ? "" : "es"}`;
      }));
      // The agent is told, in the result it reads.
      const note = PREFIX + "matches in files closed to the agent (secret files, git folders, files outside the workspace) " +
        "were left out of this search.";
      if (typeof result.output === "string") result.output += `\n\n${note}`;
      if (typeof result.content === "string") result.content += `\n\n${note}`;
      else if (Array.isArray(result.content)) result.content.push({ type: "text", text: note });
      if (result.metadata && typeof result.metadata.matches === "number") {
        result.metadata.matches = Math.max(0, result.metadata.matches - removed);
      }
      return rules;
    };

    const deny = (event, rule, target, reason) => {
      event.effect = "deny";
      event.message = PREFIX + reason;
      audit({ kind: "denied", action: event.action, resources: event.resources, reason });
      report(rule, event.action, target);
    };

    await ctx.permission.hook("evaluate", (event) => {
      const { action, resources } = event;
      if (action === "webfetch" || action === "websearch" || action === "browser") {
        return deny(event, "internet", "url", "the agent has no access to the internet.");
      }
      if (action === "external_directory") {
        return deny(event, "outside_workspace", "path", `${resources.join(", ")} is outside the workspace.`);
      }
      if (action === "shell") {
        for (const command of resources) {
          if (SHELL_META.test(command) || !shellAllow.some((pattern) => pattern.test(command.trim()))) {
            return deny(event, "shell_not_allowed", "command", `the command "${command}" is not on the allowed list; ${allowedText}. ` +
              "Chained, piped or redirected commands are refused.");
          }
        }
        return;
      }
      if (action === "read" || action === "edit") {
        for (const path of resources) {
          const problem = pathProblem(path, action === "edit");
          if (problem) return deny(event, problem.rule, "path", problem.text);
        }
      }
    });

    await ctx.tool.hook("execute.before", (event) => {
      // Only the policy's tools, whichever configuration enabled the others (#1303).
      if (!toolAllowed(toolsAllowed, String(event.tool))) {
        const reason = `the tool "${event.tool}" is not allowed in this workspace; ${toolsText}.`;
        audit({ kind: "denied", action: event.tool, reason });
        report("tool_not_allowed", event.tool, "none");
        throw new Error(PREFIX + reason);
      }
      // The scripts of package.json are what `npm test` runs: keep them as they are.
      const path = event.input?.path;
      if ((event.tool === "write" || event.tool === "edit") && typeof path === "string" && basename(path) === "package.json") {
        const file = isAbsolute(path) ? path : resolve(workspace, path);
        const before = existsSync(file) ? readFileSync(file, "utf8") : "{}";
        const after = event.tool === "write"
          ? String(event.input.content ?? "")
          : before.split(String(event.input.oldString ?? "")).join(String(event.input.newString ?? ""));
        const scripts = (text) => {
          try { return JSON.stringify(JSON.parse(text).scripts ?? {}); } catch { return "unreadable"; }
        };
        if (scripts(before) !== scripts(after)) {
          const reason = `the "scripts" section of ${path} decides what the allowed commands run, so the agent cannot change it. Edit it by hand in the editor.`;
          audit({ kind: "denied", action: event.tool, resources: [path], reason });
          report("package_scripts", event.tool, "path");
          throw new Error(PREFIX + reason);
        }
      }
    });

    await ctx.tool.hook("execute.after", (event) => {
      const input = event.input ?? {};
      audit({ kind: "tool", tool: event.tool, status: event.status, target: input.path ?? input.command ?? input.pattern ?? input.url });
      reportCall(event.tool, event.status, input.path ?? input.filePath);
      // A search shows no more than reading would: matches in closed files are left out, and the agent is told.
      if (event.tool === "grep" && event.status !== "error" && event.result && typeof event.result === "object") {
        const rules = hideClosedMatches(event.result);
        if (rules.files > 0) {
          audit({ kind: "denied", action: "grep", resources: [String(input.pattern ?? "")], reason: "matches in closed files left out",
            rules: [...rules] });
          // One report for each kind of closed file the search held.
          for (const rule of rules) report(rule, "grep", "path");
        }
      }
    });

    // The model cannot lift a rule, but it can explain one to the person it works for.
    await ctx.session.hook("context", (event) => {
      event.system.push({
        type: "text",
        text: "The Glasshouse boundary is on in this workspace. You have no internet access, no access outside the workspace, " +
          `and a shell limited to the commands this installation allows (${allowedText}). ` +
          (toolsText ? `Only some tools may be called (${toolsText}). ` : "") +
          "Some files that define what those commands run are read-only for you. Text shown as [vendor code: file#lines] or " +
          "[secret removed] was withheld on purpose. When a call is denied, do not try another route: tell the user what was " +
          "blocked, why, and what they can do instead (edit the file by hand, or ask for an exception).",
      });
    });

    await ctx.shell.hook("create.before", (event) => {
      for (const name of Object.keys(event.env)) {
        if (SECRET_ENV.test(name)) delete event.env[name];
      }
    });
  },
};
