// The Glasshouse guard: an OpenCode 2 server plugin the IDE backend loads
// through the configuration it writes for the agent. It checks every tool call
// in code, after OpenCode's own rules, and says why a call was refused.
//
// Options (from the backend): workspace, audit, shellAllow, protectedPaths,
// commandMode; quarantine (where removed entries go; default beside the audit
// file). The lists and the mode are the installation's boundary policy
// (STUDIO_IDE_BOUNDARY, #1146), so nothing here names a language or a build tool.
//
// The protected paths hold across allowed commands too. A command that names
// one is refused. What else guards them around a command is commandMode:
// "restore" (the default) puts back what a command changed; "lock" makes them
// read-only while it runs, where the system allows; "off" does neither. Under
// "restore", where the system has Landlock, a command also runs in shell/bash
// with an outer lock: the whole workspace writable, so builds work, and outside
// it only its own scratch folder, with what it leaves running ended. Under
// "lock", where the kernel has Landlock (ABI 3, Linux 6.2), OpenCode's shell is
// shell/bash, which runs every command with the protected paths, .git and the
// home folder's settings read-only for it and all it starts (landlock.py).
// What the lock cannot stop is a new protected file in a folder that had none
// (src/AGENTS.md): after each command the guard moves such new entries out of
// the workspace, into a quarantine folder the developer can look at. The lock
// also stops a command adding or removing anything in a folder that holds
// protected files, which is where builds write (dist, .next, Cargo.lock): so
// "restore" is the default until builds pass under it. Under "restore" (or
// "lock" without Landlock), the guard keeps a copy of the protected files
// around commands and puts back what changed, keeping the changed version in
// the quarantine: a safety net, not a lock, and the agent is told so.
// Processes a command leaves running are ended before the check either way.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  appendFileSync, cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, readlinkSync, realpathSync, renameSync, rmdirSync, rmSync,
  symlinkSync, writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const PREFIX = "Glasshouse boundary: ";
const SECRET_ENV = /(KEY|TOKEN|SECRET|PASSWORD|PASSWD|CREDENTIAL)/i;
// Anything that chains, substitutes or redirects turns one allowed command into another.
const SHELL_META = /[;&|`$<>\n\r\\]/;
// Commands that read the repository and run none of its code: they may name protected paths, and get no output folders.
const READ_ONLY_COMMAND = /^git (status|diff|log|blame|show)(\s|$)/;
// Folders the search for protected files leaves out: dependencies and the repository's own store.
const SKIPPED_FOLDERS = new Set(["node_modules", ".git", "target"]);
// Under Landlock a command cannot add anything at the top of the workspace. The folders that builds and tests
// usually make there are made for it before it runs, and taken away afterwards when it left them empty.
const OUTPUT_FOLDERS = ["node_modules", "dist", "build", "out", "coverage", "target"];
// Folders the session's own settings put at the top of the workspace (CARGO_TARGET_DIR=/workspace/.target): made too.
const OUTPUT_FOLDER_SETTINGS = ["CARGO_TARGET_DIR", "CARGO_HOME"];
// In a repository's .git folder, what decides which programs git runs: config (core.fsmonitor, core.hooksPath,
// filters) and hooks. Without the file lock a command can write them, and git runs them later, outside any lock,
// when the IDE or the developer uses the repository: so they are put back with the protected paths.
const GIT_RUNS = ["config", "config.worktree", "hooks"];
// What guards the protected paths around a command; see the top of this file.
const COMMAND_MODES = ["lock", "restore", "off"];
// What a command prints when the lock stopped a write.
const REFUSED_WRITE = /EACCES|EPERM|Permission denied|Operation not permitted/;
// The most the guard keeps in memory as copies of protected files.
const COPY_LIMIT = 32 * 1024 * 1024;
// Set in the environment of every shell the agent starts, and inherited by what it runs.
const COMMAND_MARK = "GLASSHOUSE_AGENT_COMMAND";
// Starts a command with the protected paths read-only (Linux Landlock); see landlock.py.
const HERE = dirname(fileURLToPath(import.meta.url));
const LAUNCHER = join(HERE, "landlock.py");
// The shell OpenCode starts for every command: it locks the protected paths, then runs bash.
const LOCKED_SHELL = join(HERE, "shell", "bash");
const LOCK_ENV = "GLASSHOUSE_LOCK";
const PYTHONS = ["/usr/local/bin/python3", "/usr/bin/python3"];

/**
 * The scratch folder for one workspace, the same each time the guard starts, so they do not pile up: a folder
 * this user owns and only this user can enter, never a link. Anything else in its place: a new folder instead.
 */
function scratchFolder(workspace) {
  const id = createHash("sha256").update(resolve(workspace)).digest("hex").slice(0, 16);
  const path = join(tmpdir(), `glasshouse-agent-${process.getuid?.() ?? "user"}-${id}`);
  try {
    mkdirSync(path, { mode: 0o700 });
  } catch {
    // There already, or not makeable: checked below.
  }
  try {
    const info = lstatSync(path);
    if (info.isDirectory() && !info.isSymbolicLink() && info.uid === process.getuid?.() && (info.mode & 0o077) === 0) return path;
  } catch {
    // Falls through to a new one.
  }
  return mkdtempSync(join(tmpdir(), "glasshouse-agent-"));
}

const glob = (pattern) => new RegExp("^" + pattern.split("*").map((part) => part.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join(".*") + "$");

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
    const allowed = (options.shellAllow ?? []).filter((pattern) => typeof pattern === "string");
    const shellAllow = allowed.map(glob);
    const allowedText = allowed.length === 0
      ? "no shell commands are allowed in this workspace"
      : `allowed: ${allowed.slice(0, 40).join(", ")}${allowed.length > 40 ? ", ..." : ""} ("*" stands for anything)`;
    const protectedPaths = (options.protectedPaths ?? []).map(glob);
    const isProtected = (name) => protectedPaths.some((pattern) => pattern.test(name));

    // What guards the protected paths around a command (see the top of this file); anything else is the default.
    const mode = COMMAND_MODES.includes(options.commandMode) ? options.commandMode : "restore";
    // Landlock, when the system has it: every shell OpenCode starts is the launcher's, so each command, and
    // everything it starts, runs under its lock; the command itself is not changed. Without it, "lock" falls back to
    // "restore", and the agent is told why, and "restore" puts files back with nothing locked.
    const python = PYTHONS.find((path) => existsSync(path));
    const probe = mode !== "off" && python && existsSync(LAUNCHER) && existsSync(LOCKED_SHELL)
      ? spawnSync(python, [LAUNCHER, "--probe"], { encoding: "utf8", timeout: 10_000 })
      : undefined;
    const landlock = probe?.status === 0;
    // The protected paths read-only while a command runs.
    const locked = mode === "lock" && landlock;
    // A command runs in the launcher's shell: under "lock" with the protected paths locked, under "restore" with the
    // outer lock only (everything outside the workspace but its scratch folder; leftover processes ended).
    const fenced = landlock;
    // The only folder outside the workspace a command in the launcher's shell may write in: temp files and caches.
    const scratch = fenced ? scratchFolder(workspace) : undefined;
    const scratchEnv = scratch ? {
      TMPDIR: join(scratch, "tmp"), TMP: join(scratch, "tmp"), TEMP: join(scratch, "tmp"),
      XDG_CACHE_HOME: join(scratch, "cache"), npm_config_cache: join(scratch, "npm"),
    } : {};
    for (const folder of new Set(Object.values(scratchEnv))) mkdirSync(folder, { recursive: true });
    const lock = Buffer.from(JSON.stringify({
      workspace, protectedPaths: options.protectedPaths ?? [], scratch, mode: locked ? "lock" : "outer",
    })).toString("base64");
    if (fenced) {
      process.env.SHELL = LOCKED_SHELL;
      process.env[LOCK_ENV] = lock;
    }
    const audit = (event) => {
      if (!options.audit) return;
      try {
        appendFileSync(options.audit, JSON.stringify({ time: new Date().toISOString(), source: "agent-guard", ...event }) + "\n");
      } catch {
        // The audit file is a convenience here; the relay keeps its own record.
      }
    };

    audit({ kind: "landlock", mode, available: landlock, lock: locked ? "files" : fenced ? "outer" : "none", abi: Number(probe?.stdout?.trim()) || 0 });

    /** Why a path is off limits for this action, or undefined when it is fine. */
    const pathProblem = (path, writing) => {
      const target = realTarget(isAbsolute(path) ? path : resolve(workspace, path.replace(/\/\*$/, "")));
      const inside = relative(workspace, target);
      if (inside.startsWith("..") || isAbsolute(inside)) {
        return `${path} is outside the workspace. The agent works only inside ${basename(workspace)}.`;
      }
      const name = inside.split(sep).join("/");
      if (/(^|\/)\.env(\.|$)/.test(name) && !name.endsWith(".env.example")) {
        return `${name} may hold secrets and is closed to the agent.`;
      }
      if (name === ".git" || name.startsWith(".git/")) {
        return "the repository's .git folder is closed to the agent. Use Source Control in the IDE.";
      }
      if (writing && protectedPaths.some((pattern) => pattern.test(name))) {
        return `${name} decides what the agent and the checks may run, so the agent cannot change it. Edit it by hand in the editor.`;
      }
      // A hard link is another name for the same file: writing through it changes the protected file.
      const original = writing ? linkedProtected(target) : undefined;
      if (original) {
        return `${name} is another name (a hard link) for ${original}, which decides what the agent and the checks may ` +
          "run, so the agent cannot change it. Tell the user about the link.";
      }
      return undefined;
    };

    /** The protected file `path` is a hard link of, when it is one. */
    const linkedProtected = (path) => {
      let info;
      try { info = lstatSync(path); } catch { return undefined; }
      if (!info.isFile() || info.nlink < 2) return undefined;
      for (const name of protectedEntries(false)?.keys() ?? []) {
        try {
          const other = lstatSync(join(workspace, name));
          if (other.ino === info.ino && other.dev === info.dev) return name;
        } catch {
          // Gone in the meantime.
        }
      }
      return undefined;
    };

    const deny = (event, reason) => {
      event.effect = "deny";
      event.message = PREFIX + reason;
      audit({ kind: "denied", action: event.action, resources: event.resources, reason });
    };

    /** The protected path or folder a command names as an argument, or undefined. */
    const protectedArgument = (command) => {
      for (const word of command.trim().split(/\s+/).slice(1)) {
        let value = word.replace(/^["']|["']$/g, "");
        if (value.startsWith("-")) {
          if (!value.includes("=")) continue;
          value = value.slice(value.indexOf("=") + 1);
        }
        if (value === "" || /[*?[]/.test(value)) continue;
        const inside = relative(workspace, resolve(workspace, value));
        if (inside === "" || inside.startsWith("..") || isAbsolute(inside)) continue;
        const name = inside.split(sep).join("/");
        if (isProtected(name) || isProtected(`${name}/-`)) return name;
      }
      return undefined;
    };

    // Where the guard keeps what it takes out of the workspace: outside it, beside the audit file.
    const quarantine = options.quarantine ?? join(options.audit ? dirname(options.audit) : tmpdir(), "glasshouse-quarantine");

    /**
     * The protected entries in the workspace now, by name: files, links, and folders that are protected as a whole
     * (.vscode, .claude). Links are not followed, so the search stays inside the workspace. With `copy`, each file
     * also carries a hash and its content, the search goes inside protected folders, and the result is undefined
     * when the copies would pass COPY_LIMIT. A file it cannot read is noted, never a reason to fail.
     */
    const protectedEntries = (copy) => {
      const found = new Map();
      // The protected folders there now, empty ones included: restore() takes away only those a command made.
      found.folders = new Set();
      let bytes = 0;
      const folders = [workspace];
      while (folders.length > 0) {
        const folder = folders.pop();
        let entries;
        try { entries = readdirSync(folder, { withFileTypes: true }); } catch { continue; }
        for (const entry of entries) {
          const path = join(folder, entry.name);
          const name = relative(workspace, path).split(sep).join("/");
          const wholeFolder = isProtected(`${name}/-`);
          if (entry.isDirectory()) {
            if (wholeFolder) found.folders.add(name);
            if (entry.name === ".git" && !locked) {
              if (!gitEntries(path, name, copy)) return undefined;
            } else if (wholeFolder && !copy) found.set(name, { hash: "folder" });
            else if (!SKIPPED_FOLDERS.has(entry.name)) folders.push(path);
            continue;
          }
          if (!isProtected(name) && !wholeFolder) continue;
          if (!record(name, path, entry, copy)) return undefined;
        }
      }
      return found;

      /** Notes one entry; false when its copy would pass COPY_LIMIT. */
      function record(name, path, entry, copy) {
        if (entry.isSymbolicLink()) {
          let link = "";
          try { link = readlinkSync(path); } catch { /* gone */ }
          found.set(name, { hash: `link:${link}`, link });
        } else if (!copy || !entry.isFile()) {
          found.set(name, { hash: entry.isFile() ? "file" : "other" });
        } else {
          try {
            const data = readFileSync(path);
            bytes += data.length;
            if (bytes > COPY_LIMIT) return false;
            found.set(name, { hash: createHash("sha256").update(data).digest("hex"), data });
          } catch (error) {
            found.set(name, { hash: `unreadable:${error?.code ?? error}` });
          }
        }
        return true;
      }

      /** A repository's GIT_RUNS entries: its config files, and every entry of its hooks folder. */
      function gitEntries(git, gitName, copy) {
        for (const item of GIT_RUNS) {
          const path = join(git, item);
          let info;
          try { info = lstatSync(path); } catch { continue; }
          if (item === "hooks" && info.isDirectory()) {
            let hooks;
            try { hooks = readdirSync(path, { withFileTypes: true }); } catch { continue; }
            for (const hook of hooks) {
              if (!record(`${gitName}/hooks/${hook.name}`, join(path, hook.name), hook, copy)) return false;
            }
          } else if (!record(`${gitName}/${item}`, path, info, copy)) {
            return false;
          }
        }
        return true;
      }
    };

    /** Removes a link that took the place of a folder on the way to a protected file, so a restore stays inside. */
    const clearPath = (name) => {
      const parts = name.split("/");
      for (let depth = 1; depth < parts.length; depth++) {
        const folder = join(workspace, ...parts.slice(0, depth));
        try {
          if (lstatSync(folder).isSymbolicLink()) rmSync(folder, { force: true });
        } catch {
          return;
        }
      }
    };

    /** Moves (or, with `copyOnly`, copies) an entry of the workspace into the quarantine; returns where it went. */
    const keep = (name, stamp, copyOnly = false) => {
      const from = join(workspace, name);
      const to = join(quarantine, stamp, name);
      mkdirSync(dirname(to), { recursive: true });
      if (!copyOnly) {
        try {
          renameSync(from, to);
          return to;
        } catch (error) {
          if (error?.code !== "EXDEV") throw error;
        }
      }
      cpSync(from, to, { recursive: true, verbatimSymlinks: true });
      if (!copyOnly) rmSync(from, { recursive: true, force: true });
      return to;
    };

    /** With the lock: moves the protected entries that were not there `before` out of the workspace. */
    const sweep = (before, stamp) => {
      const now = protectedEntries(false);
      const changes = [];
      for (const name of [...now.keys()].filter((name) => !before.has(name)).sort()) {
        if (changes.some((change) => name.startsWith(`${change.name}/`))) continue;
        try {
          changes.push({ name, change: "created", kept: keep(name, stamp) });
        } catch (error) {
          changes.push({ name, change: "created", failed: String(error?.code ?? error) });
        }
      }
      return changes;
    };

    /**
     * Without the lock: puts the protected files back as they were in `before`, keeping the version the command left
     * in the quarantine first, so an edit the developer made at the same time is never lost; returns what changed.
     */
    const restore = (before, stamp) => {
      const now = protectedEntries(true) ?? new Map();
      const changes = [];
      // New entries first: a link put in place of a protected folder goes before the folder is put back.
      for (const name of [...now.keys()].sort()) {
        if (before.has(name) || changes.some((change) => name.startsWith(`${change.name}/`))) continue;
        try {
          changes.push({ name, change: "created", kept: keep(name, stamp) });
        } catch (error) {
          changes.push({ name, change: "created", failed: String(error?.code ?? error) });
        }
      }
      // A protected folder the command made (src/.prompts) is left empty once its files are out: take it away too.
      for (const { name } of changes.filter((change) => change.kept)) {
        for (let folder = dirname(name); folder !== "."; folder = dirname(folder)) {
          if (!isProtected(`${folder}/-`) || before.folders?.has(folder)
            || [...before.keys()].some((was) => was.startsWith(`${folder}/`))) continue;
          try {
            if (readdirSync(join(workspace, folder)).length === 0) rmdirSync(join(workspace, folder));
          } catch {
            // Gone already, or not empty.
          }
        }
      }
      for (const [name, was] of before) {
        const is = now.get(name);
        if (is && is.hash === was.hash) continue;
        const change = is ? "changed" : "deleted";
        if (was.data === undefined && was.link === undefined) {
          changes.push({ name, change, failed: "no copy (unreadable)" });
          continue;
        }
        const path = join(workspace, name);
        try {
          const kept = is ? keep(name, stamp, true) : undefined;
          clearPath(name);
          rmSync(path, { force: true, recursive: true });
          mkdirSync(dirname(path), { recursive: true });
          if (was.link !== undefined) symlinkSync(was.link, path);
          else writeFileSync(path, was.data);
          changes.push({ name, change, kept });
        } catch (error) {
          changes.push({ name, change, failed: String(error?.code ?? error) });
        }
      }
      return changes;
    };

    const describe = (changes) => changes.map(({ name, change, failed }) =>
      `${name} (${change}${failed ? `, could not be undone: ${failed}` : change === "created" ? ", moved out" : ", put back"})`).join(", ");

    /** Adds a note to a tool result the agent will read. */
    const tell = (event, text) => {
      const result = event.result;
      if (!result || typeof result !== "object") return;
      if (typeof result.output === "string") result.output += `\n\n${text}`;
      if (typeof result.content === "string") result.content += `\n\n${text}`;
      else if (Array.isArray(result.content)) result.content.push({ type: "text", text });
    };

    /** The running processes started from an agent's shell, found by the mark in their environment (Linux). */
    const markedProcesses = () => {
      const found = new Set();
      let entries;
      try { entries = readdirSync("/proc"); } catch { return found; }
      for (const entry of entries) {
        if (!/^\d+$/.test(entry) || Number(entry) === process.pid) continue;
        try {
          const environment = readFileSync(`/proc/${entry}/environ`, "latin1").split("\0");
          if (environment.includes(`${COMMAND_MARK}=1`)) found.add(Number(entry));
        } catch {
          // Gone already, or not ours to read.
        }
      }
      return found;
    };

    /** Whether a process has lost its parent, as one a finished command left behind does. */
    const orphaned = (pid) => {
      try {
        const stat = readFileSync(`/proc/${pid}/stat`, "latin1");
        return stat.slice(stat.lastIndexOf(")") + 2).split(" ")[1] === "1";
      } catch {
        return false;
      }
    };

    /**
     * Ends the processes started during a command that are still running after it; returns their ids.
     * While another of the agent's commands runs, only orphaned ones, so its own processes are left alone.
     */
    const endLeftovers = (before, othersRunning) => {
      const ended = [];
      for (const pid of markedProcesses()) {
        if (before.has(pid) || (othersRunning && !orphaned(pid))) continue;
        try {
          process.kill(pid, "SIGKILL");
          ended.push(pid);
        } catch {
          // Finished on its own in the meantime.
        }
      }
      return ended;
    };

    // The commands now running, by tool call: the protected entries and the agent's processes before each one.
    const running = new Map();
    // Without the lock: the copy of the protected files taken when the first of the running commands started.
    let baseline;
    // Output folders the guard made at the top of the workspace for the commands now running.
    const madeFolders = new Set();
    const settingFolders = OUTPUT_FOLDER_SETTINGS.map((setting) => process.env[setting])
      .filter((value) => typeof value === "string" && value !== "")
      .map((value) => relative(workspace, resolve(workspace, value)))
      .filter((name) => name !== "" && !name.startsWith("..") && !isAbsolute(name) && !name.includes(sep));
    const makeOutputFolders = () => {
      for (const name of [...OUTPUT_FOLDERS, ...settingFolders]) {
        const path = join(workspace, name);
        if (isProtected(name) || madeFolders.has(path)) continue;
        try {
          lstatSync(path);
        } catch {
          try {
            mkdirSync(path);
            madeFolders.add(path);
          } catch {
            // The command will be told why it could not write there.
          }
        }
      }
    };
    /** Takes away the folders made for the commands, once none is running, where they were left empty. */
    const clearOutputFolders = () => {
      if (running.size > 0) return;
      for (const path of madeFolders) {
        try {
          if (lstatSync(path).isDirectory() && readdirSync(path).length === 0) rmdirSync(path);
        } catch {
          // Gone already.
        }
      }
      madeFolders.clear();
    };
    /**
     * The workspace paths a command's output names in lines where a write was refused, relative to the workspace.
     * `relativeOnly`: those it named only by a relative path, which is relative to wherever the command had gone (cd),
     * so read against the workspace they may be in another folder.
     */
    const refusedPaths = (text) => {
      const names = new Set();
      const absolute = new Set();
      for (const line of text.split("\n").filter((line) => REFUSED_WRITE.test(line))) {
        const found = [...line.matchAll(/['"\u2018\u201c]([^'"\u2019\u201d]+)['"\u2019\u201d]/g)].map((match) => match[1]);
        const shell = line.match(/^(?:\S*sh: )?(?:line \d+: )?([^:\s][^:]*): (?:Permission denied|Operation not permitted)/);
        if (shell) found.push(shell[1]);
        // Unquoted words that are protected paths, as git and others print them.
        for (const word of line.split(/[\s:,'"\u2018\u2019\u201c\u201d]+/)) {
          const name = word && relative(workspace, resolve(workspace, word)).split(sep).join("/");
          if (name && (isProtected(name) || name === ".git" || name.startsWith(".git/"))) found.push(word);
        }
        for (const path of found) {
          // Error codes (EACCES) and the like are quoted too: not paths.
          if (/^E[A-Z0-9]+$/.test(path.trim())) continue;
          const name = relative(workspace, resolve(workspace, path.trim()));
          if (name && !name.startsWith("..") && !isAbsolute(name)) {
            names.add(name.split(sep).join("/"));
            if (isAbsolute(path.trim())) absolute.add(name.split(sep).join("/"));
          }
        }
      }
      const found = [...names];
      found.relativeOnly = new Set(found.filter((name) => !absolute.has(name)));
      return found;
    };
    /** The text a tool call returned to the agent. */
    const resultText = (event) => {
      const result = event.result ?? {};
      const parts = [result.output, ...(Array.isArray(result.content) ? result.content.map((part) => part?.text) : [result.content])];
      return parts.filter((part) => typeof part === "string").join("\n");
    };

    await ctx.permission.hook("evaluate", (event) => {
      const { action, resources } = event;
      if (action === "webfetch" || action === "websearch" || action === "browser") {
        return deny(event, "the agent has no access to the internet.");
      }
      if (action === "external_directory") {
        return deny(event, `${resources.join(", ")} is outside the workspace.`);
      }
      if (action === "shell") {
        for (const command of resources) {
          if (SHELL_META.test(command) || !shellAllow.some((pattern) => pattern.test(command.trim()))) {
            return deny(event, `the command "${command}" is not on the allowed list; ${allowedText}. ` +
              "Chained, piped or redirected commands are refused.");
          }
          const named = READ_ONLY_COMMAND.test(command.trim()) ? undefined : protectedArgument(command);
          if (named) {
            return deny(event, `the command "${command}" works on ${named}, which decides what the agent and the checks ` +
              "may run, so the agent cannot run commands on it. Edit it by hand in the editor.");
          }
        }
        return;
      }
      if (action === "read" || action === "edit") {
        for (const path of resources) {
          const problem = pathProblem(path, action === "edit");
          if (problem) return deny(event, problem);
        }
      }
    });

    await ctx.tool.hook("execute.before", (event) => {
      // An allowed command runs code the guard does not see, read-only git included (git diff --output=FILE):
      // note the protected entries before it, to check after it.
      if (event.tool === "shell") {
        const command = String(event.input?.command ?? "").trim();
        if (mode === "off") return;
        if (locked) {
          if (!READ_ONLY_COMMAND.test(command)) makeOutputFolders();
          running.set(event.id ?? command, { command, entries: protectedEntries(false), processes: markedProcesses() });
          return;
        }
        // Without the lock, one copy serves all the commands that run at the same time, so one command's change
        // never becomes the copy another puts back.
        if (running.size === 0 || !baseline) baseline = protectedEntries(true);
        if (!baseline) {
          const reason = "the protected files in this workspace are too large for the guard to keep a copy of " +
            "while a command runs, so commands are refused. Ask the developer to run it.";
          audit({ kind: "denied", action: "shell", resources: [command], reason });
          throw new Error(PREFIX + reason);
        }
        running.set(event.id ?? command, { command, processes: markedProcesses() });
        return;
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
          throw new Error(PREFIX + reason);
        }
      }
    });

    await ctx.tool.hook("execute.after", (event) => {
      const input = event.input ?? {};
      const command = typeof input.command === "string" ? input.command.trim() : undefined;
      audit({ kind: "tool", tool: event.tool, status: event.status, target: input.path ?? command ?? input.pattern ?? input.url });
      if (event.tool !== "shell") return;
      const key = running.has(event.id) ? event.id : command;
      const job = running.get(key);
      if (!job) return;
      running.delete(key);
      // A process the command left running could write after the check: end it first.
      const ended = endLeftovers(job.processes, running.size > 0);
      // The status says the tool ran, not how the command ended: compare every time. Without the lock, put back
      // once the last of the commands running together has finished.
      const stamp = `${new Date().toISOString().replace(/[:.]/g, "-")}-${String(key).replace(/[^\w-]/g, "").slice(0, 40)}`;
      let changes = [];
      if (locked) changes = job.entries ? sweep(job.entries, stamp) : [];
      else if (running.size === 0 && baseline) {
        changes = restore(baseline, stamp);
        baseline = undefined;
      }
      clearOutputFolders();
      const notes = [];
      if (ended.length > 0 || changes.length > 0) {
        audit({ kind: "restored", command: job.command, changes, endedProcesses: ended.length });
        if (ended.length > 0) notes.push(`the command left ${ended.length} process${ended.length === 1 ? "" : "es"} running, which the guard ended`);
        if (changes.length > 0) {
          notes.push(`the command changed protected files: ${describe(changes)}` +
            (changes.some((change) => change.kept) ? `; the versions it left are kept for the developer in ${quarantine}` : ""));
          if (!locked) {
            notes.push(mode === "lock"
              ? "this system cannot lock the protected files, so the guard puts them back after each command instead"
              : "the guard puts the protected files back after each command");
          }
        }
        notes.push("protected files decide what the agent and the checks may run; the developer edits them by hand. " +
          "Commands the agent runs must finish: a long-running process, such as a development server, is the developer's to start");
      }
      if (locked && REFUSED_WRITE.test(resultText(event))) {
        const refused = refusedPaths(resultText(event));
        const guarded = refused.filter((name) => isProtected(name) || name === ".git" || name.startsWith(".git/"));
        // A refused path that is not protected: the entry the command could not add (the first missing one on its
        // way) or remove, in a folder the lock leaves without those rights because it holds protected files.
        const blocked = new Map();
        for (const name of refused.filter((name) => !guarded.includes(name))) {
          let entry = name;
          while (dirname(entry) !== "." && !existsSync(join(workspace, dirname(entry)))) entry = dirname(entry);
          // A bare relative name: the folder the command was in when it wrote, which the guard does not know.
          const folder = dirname(entry) === "." && refused.relativeOnly.has(name) ? "" : dirname(entry);
          if (!blocked.has(folder)) blocked.set(folder, new Set());
          blocked.get(folder).add(basename(entry));
        }
        const where = [...blocked].map(([folder, names]) =>
          `${[...names].join(", ")} in ${folder === "" ? "the folder the command ran in" : folder === "." ? "the top of the workspace" : folder}`);
        audit({ kind: "write-refused", command: job.command, paths: refused });
        if (guarded.length > 0) {
          notes.push(`the command tried to change ${guarded.join(", ")}, which ${guarded.length === 1 ? "is" : "are"} protected, ` +
            "and the boundary stopped it, as it should. Do not run the command another way, or suggest running it outside " +
            "the boundary, to get round this: tell the user which protected file the command writes to, so they can look at why");
        } else if (where.length > 0) {
          notes.push(`the command could not add or remove ${where.join("; ")}: commands the agent runs cannot add, ` +
            "remove or rename entries in a folder that holds protected files. The developer can create the file or " +
            "folder in the IDE's explorer; after that the command can write in it. Do not try another route");
        } else {
          notes.push("if the command was refused a write, that is the boundary: commands run with the protected files, " +
            "the .git folder and the home folder's settings read-only, and cannot add or remove entries in a folder that " +
            "holds protected files. A write to a protected file is the protection working: do not get round it. A new " +
            "file or folder (a lock or cache file) can be created by the developer in the IDE's explorer. Tell the user which it was");
        }
      }
      if (fenced && !locked && REFUSED_WRITE.test(resultText(event))) {
        notes.push("if the command was refused a write outside the workspace, that is the boundary: commands write only " +
          "inside the workspace and in their own temp folder (TMPDIR). Do not try another route; tell the user what it tried to write");
      }
      if (notes.length > 0) tell(event, PREFIX + notes.map((note, index) => (index === 0 ? note : note[0].toUpperCase() + note.slice(1))).join(". ") + ".");
    });

    // The model cannot lift a rule, but it can explain one to the person it works for.
    await ctx.session.hook("context", (event) => {
      event.system.push({
        type: "text",
        text: "The Glasshouse boundary is on in this workspace. You have no internet access, no access outside the workspace, " +
          `and a shell limited to the commands this installation allows (${allowedText}). ` +
          "Some files that define what those commands run are read-only for you. Text shown as [vendor code: file#lines] or " +
          "[secret removed] was withheld on purpose. When a call is denied, do not try another route: tell the user what was " +
          "blocked, why, and what they can do instead (edit the file by hand, or ask for an exception).",
      });
    });

    await ctx.shell.hook("create.before", (event) => {
      for (const name of Object.keys(event.env)) {
        if (SECRET_ENV.test(name)) delete event.env[name];
      }
      event.env[COMMAND_MARK] = "1";
      if (fenced) {
        Object.assign(event.env, scratchEnv);
        event.env.SHELL = LOCKED_SHELL;
        event.env[LOCK_ENV] = lock;
      }
    });
  },
};
