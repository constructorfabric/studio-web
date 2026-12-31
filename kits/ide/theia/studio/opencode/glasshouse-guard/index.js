// The Glasshouse guard: an OpenCode 2 server plugin the IDE backend loads
// through the configuration it writes for the agent. It checks every tool call
// in code, after OpenCode's own rules, and says why a call was refused.
//
// Options (from the backend): workspace, audit, relay, shellAllow,
// protectedPaths, commandMode, and tools: the tools the agent may call (`*`
// globs over the tool's name; absent, no list limits them, #1303). A tool
// outside it is refused here, in code, whatever the agent's own configuration
// enables. quarantine: where removed entries go (default beside the audit file).
// With `relay` and the connection's key in STUDIO_OPENCODE_RELAY_KEY, each
// refusal is also reported to the organization's audit through the IDE's
// relay (#1294): codes only, never the command, the path or a file. The
// refusal never waits for it. So is every tool call that ran (ADR-0092 D11,
// #1308): the tool's name, how it ended and the full path of the file it
// worked on, when it names one; never its input otherwise, never its output
// or a file's content. The relay folds them per minute, and a `read` becomes
// the audit's `file.read`.
// The lists and the mode are the installation's boundary policy
// (STUDIO_IDE_BOUNDARY, #1146), so nothing here names a language or a build tool.
//
// The options come from a configuration; the launch's STUDIO_IDE_BOUNDARY comes
// from the server and nothing in the session can change it. Where both are there,
// the options never widen the launch's policy (#1303): a command or a tool the
// launch does not list is dropped, a list the launch has cannot be dropped, its
// protected paths are always kept, and its command mode is the one used. A
// loosening found that way is ignored and reported as `policy_override`.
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
// "restore" is the default until builds pass under it. Under "restore", the
// guard keeps a copy of the protected files
// around commands and puts back what changed, keeping the changed version in
// the quarantine: a safety net, not a lock, and the agent is told so.
// Processes a command leaves running are ended before the check either way.
//
// Without Landlock the guard could find what a command leaves running only by the mark in its environment, which a
// process can clear, and so change a protected file after the check: there, unless the mode is "off", the guard
// runs no agent command at all.
import { spawnSync } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import {
  appendFileSync, chmodSync, closeSync, constants as fsConstants, cpSync, existsSync, fstatSync, lstatSync, mkdirSync, mkdtempSync, openSync, readFileSync, readSync, readdirSync, readlinkSync,
  realpathSync, renameSync, rmdirSync, rmSync, symlinkSync, writeFileSync,
} from "node:fs";
import { homedir, tmpdir } from "node:os";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
// Beside this file, not exported from it: OpenCode reads this module's exports as the plugin.
import { effectiveLists, launchPolicy, shellPattern, toolAllowed } from "./lists.js";

const PREFIX = "Glasshouse boundary: ";
const SECRET_ENV = /(KEY|TOKEN|SECRET|PASSWORD|PASSWD|CREDENTIAL)/i;
// The only variables a command the agent starts gets from the session: what a shell, the locale, the terminal and the
// toolchains in the image read. The session's own settings (STUDIO_*, the agent server's, the editor's) stay with the
// IDE: a command needs none of them, and a list of what it needs stays right as settings are added. A name the list
// keeps is still dropped when it reads as a secret (SECRET_ENV: NODE_AUTH_TOKEN, CARGO_REGISTRY_TOKEN).
const COMMAND_ENV_NAMES = new Set(["PATH", "HOME", "USER", "LOGNAME", "SHELL", "TERM", "COLORTERM", "LANG", "LANGUAGE",
  "TZ", "PWD", "OLDPWD", "SHLVL", "HOSTNAME", "EDITOR", "VISUAL", "PAGER", "COLOR", "NO_COLOR", "FORCE_COLOR", "CI",
  "DEBUG", "NODE_ENV", "NODE_VERSION", "YARN_VERSION", "TMPDIR", "TMP", "TEMP", "GIT_TERMINAL_PROMPT", "JAVA_HOME",
  "GOPATH", "GOROOT", "GOCACHE", "GOMODCACHE", "GOFLAGS", "PYTHONPATH", "VIRTUAL_ENV", "GEARS_NO_HOOKS"]);
const COMMAND_ENV_PREFIXES = ["LC_", "XDG_", "npm_config_", "COREPACK_", "CARGO_", "RUSTUP_", "GLASSHOUSE_PNPM_"];
/** A variable of the session that a command the agent starts may see. */
const commandEnvAllowed = (name) =>
  (COMMAND_ENV_NAMES.has(name) || COMMAND_ENV_PREFIXES.some((prefix) => name.startsWith(prefix))) && !SECRET_ENV.test(name);
// Anything that chains, substitutes or redirects turns one allowed command into another.
const SHELL_META = /[;&|`$<>\n\r\\]/;
// Commands that read the repository and run none of its code: they may name protected paths, and get no output folders.
const READ_ONLY_COMMAND = /^git (status|diff|log|blame|show)(\s|$)/;
// Folders the search for protected files leaves out: dependencies and the repository's own store.
const SKIPPED_FOLDERS = new Set(["node_modules", ".git", "target"]);
// The package managers that run a project's scripts. Pointed at a folder (--prefix, --dir, --filter ./x), they read
// the package.json and .npmrc there, so that folder must be one the guard checks.
const PACKAGE_MANAGERS = new Set(["npm", "pnpm", "yarn", "npx"]);
// Settings the protected .npmrc files hold that decide what a package manager runs or which settings it reads. npm
// and pnpm take any setting on the command line too (--script-shell=x, --config.node-options=x), so a command may not
// set these there either.
const RUN_SETTINGS = new Set(["script-shell", "shell", "node-options", "userconfig", "globalconfig", "global-config",
  "npmrc", "onload-script", "init-module", "node-gyp", "git", "editor", "browser", "viewer", "call"]);
// Under Landlock a command cannot add anything at the top of the workspace. The folders that builds and tests
// usually make there are made for it before it runs, and taken away afterwards when it left them empty.
const OUTPUT_FOLDERS = ["node_modules", "dist", "build", "out", "coverage", "target"];
// Folders the session's own settings put at the top of the workspace (CARGO_TARGET_DIR=/workspace/.target): made too.
const OUTPUT_FOLDER_SETTINGS = ["CARGO_TARGET_DIR", "CARGO_HOME"];
// In a repository's .git folder, what decides which programs git runs: config (core.fsmonitor, core.hooksPath,
// filters), hooks, and commondir, which sends git to another folder's config and hooks. Without the file lock a
// command can write them, and git runs them later, outside any lock, when the IDE or the developer uses the
// repository: so they are put back with the protected paths.
const GIT_RUNS = ["config", "config.worktree", "hooks", "commondir"];
// What guards the protected paths around a command; see the top of this file.
// What protectedArgument says when it cannot tell what bash would pass.
const UNCLEAR = Symbol("unclear");

/** A secret file (SECRET_FILES below), closed to the agent's reads whatever the tool reads it with. */
const secretName = (name) => SECRET_FILES.some((pattern) => pattern.test(name));
/** A file inside a git folder (GIT_FOLDER below), at any depth: git's own data, config and hooks. */
const inGitFolder = (name) => GIT_FOLDER.test(name);
/** Names a closed file could have, to test a file pattern a command names against. */
const CLOSED_SAMPLES = [".env", ".env.local", ".env.example", "prod.env", "a/.env", "a/.env.local", "a/prod.env",
  ".git", ".git/config", "a/.git", "a/.git/config", ".cf-studio/retired-root.git/config"];
// The section of one file in git's diff output (git diff, git log -p, git show): it runs to the next file's, or the
// next commit's.
const DIFF_HEAD = /^diff --(?:git|cc|combined) (.*)$/;
const COMMIT_HEAD = /^commit [0-9a-f]{7,}/;

/** The file names a diff's head line names (a/x b/x, quoted when they hold spaces, without prefixes, or one name). */
function diffFiles(rest) {
  const quoted = [...rest.matchAll(/"((?:[^"\\]|\\.)*)"/g)].map((match) => match[1].replace(/\\(.)/g, "$1"));
  const names = quoted.length > 0 ? quoted : (/^a\/(.*) b\/(.*)$/.exec(rest)?.slice(1) ?? rest.split(" "));
  return names.map((name) => name.replace(/^[ab]\//, ""));
}
// A restore that failed for want of a copy: retrying cannot help, so it does not hold back the next tool call.
const NO_COPY = "no copy (unreadable)";
// What a command prints when the lock stopped a write.
const REFUSED_WRITE = /EACCES|EPERM|Permission denied|Operation not permitted/;
// The most the guard keeps in memory as copies of protected files.
const COPY_LIMIT = 32 * 1024 * 1024;
// Set in the environment of every shell the agent starts, and inherited by what it runs. Its value is this guard's own
// (random, per guard), so a guard ends only what its own commands started, never a command of another guard that
// runs beside it (two IDE windows on one session).
const COMMAND_MARK = "GLASSHOUSE_AGENT_COMMAND";
// How long the guard waits for the launcher of a command still running to end what it started, before it ends
// what is left itself.
const LAUNCHER_STOP_MS = 2000;
/** Waits without giving up the thread: the hook after a tool call checks the files only once the command has ended. */
const pause = (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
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

/**
 * corepack's cache for the agent's commands (COREPACK_HOME in the scratch folder): under the lock they cannot write
 * the session's own (`from`, the image's /opt/corepack), so a project pinning another package-manager version could
 * not fetch it. Nor should they: what they wrote there would run later outside the lock, in the developer's terminal
 * and git hooks. The first time, the session's cache is copied in, so the versions the image carries work offline.
 * Copied to a temporary name and renamed, so a guard beside this one never sees half a copy. Best effort: without it,
 * corepack fetches into the empty folder.
 */
function seedCorepack(from, to) {
  if (!from || existsSync(to)) return;
  try {
    if (!lstatSync(from).isDirectory()) return;
    const part = `${to}.${randomBytes(4).toString("hex")}`;
    try {
      cpSync(from, part, { recursive: true });
      renameSync(part, to);
    } finally {
      rmSync(part, { recursive: true, force: true });
    }
  } catch {
    // Not there, unreadable, or another guard was first: corepack's own cache is empty or already seeded.
  }
}

// A repository's git folder, at any depth (a session's sources sit in folders under the workspace), and the root
// repository Studio's entrypoint retires to .cf-studio/retired-root.git: closed to the agent's tools.
const GIT_FOLDER = /(^|\/)\.git(\/|$)|(^|\/)\.cf-studio\/retired-root\.git(\/|$)/;

// A glob over paths, whose "*" also stands for a line break: a folder's name may hold one. Commands keep `shellPattern` (lists.js),
// where a line break is not "anything" (`git diff*` must not cover a second command on the next line).
const pathGlob = (pattern) => new RegExp("^" + pattern.replace(/\*+/g, "*").split("*").map((part) => part.replace(/[.+?^${}()|[\]\\]/g, "\\$&")).join("[\\s\\S]*") + "$");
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

/** Whether an error says only that a path is not there (gone, or a file on the way): anything else is a gap. */
const absent = (error) => error?.code === "ENOENT" || error?.code === "ENOTDIR";

/** A path's permission bits, or undefined when it is gone. */
function modeOf(path) {
  try { return lstatSync(path).mode & 0o7777; } catch { return undefined; }
}

/** Whether a path is a link (not followed). */
function isLink(path) {
  try { return lstatSync(path).isSymbolicLink(); } catch { return false; }
}

/** Whether a folder holds anything but folders, at any depth; links are not followed. */
function holdsFiles(path) {
  let entries;
  try { entries = readdirSync(path, { withFileTypes: true }); } catch { return false; }
  return entries.some((entry) => !entry.isDirectory() || holdsFiles(join(path, entry.name)));
}

/** The sha256 of a file, read in pieces, for one too large to keep a copy of. */
function hashFile(path) {
  const hash = createHash("sha256");
  const fd = openSync(path, "r");
  const piece = Buffer.allocUnsafe(1024 * 1024);
  try {
    let read;
    while ((read = readSync(fd, piece, 0, piece.length, null)) > 0) hash.update(piece.subarray(0, read));
  } finally {
    closeSync(fd);
  }
  return hash.digest("hex");
}

// A git config is read up to this much for the files it makes git load or run; past it, the scan is incomplete.
const CONFIG_LIMIT = 1024 * 1024;
// Includes are followed this deep at most, as git does.
const INCLUDE_DEPTH = 10;

/** A git config value as git reads it: quotes and escapes taken off, a comment after it dropped. */
function configValue(raw) {
  let out = "";
  let quoted = false;
  for (let i = 0; i < raw.length; i++) {
    const char = raw[i];
    if (char === "\\" && i + 1 < raw.length) {
      const next = raw[++i];
      out += next === "n" ? "\n" : next === "t" ? "\t" : next;
    } else if (char === '"') quoted = !quoted;
    else if (!quoted && (char === "#" || char === ";")) break;
    else out += char;
  }
  return out.trim();
}

/**
 * What a git config names that git loads or runs: the files of its [include] and [includeIf "..."] sections, every
 * condition taken as met, and core.hooksPath, as written.
 */
function gitConfigRefs(text) {
  const includes = [];
  const hooks = [];
  let section = "";
  for (const raw of text.split(/\r?\n/)) {
    let line = raw.trim();
    if (line === "" || line.startsWith("#") || line.startsWith(";")) continue;
    const head = /^\[\s*([A-Za-z0-9.-]+)(?:\s+"(?:[^"\\]|\\.)*")?\s*\](.*)$/.exec(line);
    if (head) {
      section = head[1].toLowerCase();
      line = head[2].trim();
      if (line === "") continue;
    }
    const pair = /^([A-Za-z][A-Za-z0-9-]*)\s*=\s*(.*)$/.exec(line);
    if (!pair) continue;
    const key = pair[1].toLowerCase();
    if ((section === "include" || section === "includeif") && key === "path") includes.push(configValue(pair[2]));
    else if (section === "core" && key === "hookspath") hooks.push(configValue(pair[2]));
  }
  return { includes: includes.filter(Boolean), hooks: hooks.filter(Boolean) };
}

/** A path from git's config, ~/ taken as the home folder. */
const homePath = (path) => (path === "~" || path.startsWith("~/") ? join(homedir(), path.slice(1)) : path);

/**
 * The start of a small file git reads (a .git file, a commondir): at most 4096 bytes, never the whole file. Opened
 * without waiting, and read only when it is a regular file: a FIFO put in its place would otherwise block the guard.
 */
function readHead(path) {
  const fd = openSync(path, fsConstants.O_RDONLY | fsConstants.O_NONBLOCK);
  try {
    if (!fstatSync(fd).isFile()) throw Object.assign(new Error(`${path} is not a regular file`), { code: "ENOTREG" });
    const head = Buffer.alloc(4096);
    return head.toString("utf8", 0, readSync(fd, head, 0, head.length, 0));
  } finally {
    closeSync(fd);
  }
}

/** A package.json larger than this is not read: it is reported as one the guard cannot check. */
const MAX_PACKAGE = 4 * 1024 * 1024;

/**
 * A package.json's text, read only when it is a regular file and opened without waiting: a FIFO put in its place
 * would otherwise block the guard. Larger than MAX_PACKAGE: an error, so it counts as unreadable.
 */
function readRegular(path) {
  const fd = openSync(path, fsConstants.O_RDONLY | fsConstants.O_NONBLOCK);
  try {
    const info = fstatSync(fd);
    if (!info.isFile()) throw Object.assign(new Error(`${path} is not a regular file`), { code: "ENOTREG" });
    if (info.size > MAX_PACKAGE) throw Object.assign(new Error(`${path} is too large`), { code: "EFBIG" });
    return readFileSync(fd, "utf8");
  } finally {
    closeSync(fd);
  }
}

/**
 * The words bash passes for a command, quotes taken off, or undefined for an unclosed quote. Only plain words reach
 * here: SHELL_META refuses $, `, \ and the rest, so nothing inside quotes expands.
 */
function shellWords(command) {
  const words = [];
  let word;
  let quote;
  for (const char of command) {
    if (quote) {
      if (char === quote) quote = undefined;
      else word += char;
    } else if (char === "'" || char === '"') {
      quote = char;
      word ??= "";
    } else if (/\s/.test(char)) {
      if (word !== undefined) words.push(word);
      word = undefined;
    } else {
      word = (word ?? "") + char;
    }
  }
  if (quote) return undefined;
  if (word !== undefined) words.push(word);
  return words;
}

// A file pattern in a command expands to at most this many alternatives ({a,b}{c,d} makes four); past it, the
// pattern is taken to match everything, so the command is refused.
const BRACE_LIMIT = 64;

/** Where the [...] set that opens at `i` closes, or -1 when it does not. */
const setEnd = (pattern, i) => pattern.indexOf("]", i + 2);

/** A file pattern's {a,b} alternatives, written out; null past BRACE_LIMIT, [] for an unclosed brace. */
function expandBraces(pattern) {
  let open = -1;
  let depth = 0;
  for (let i = 0; i < pattern.length; i++) {
    const char = pattern[i];
    if (char === "[" && setEnd(pattern, i) > 0) { i = setEnd(pattern, i); continue; }
    if (char === "{") { if (depth++ === 0) open = i; continue; }
    if (char !== "}" || depth === 0 || --depth > 0) continue;
    const options = [];
    let from = open + 1;
    let inner = 0;
    for (let j = open + 1; j < i; j++) {
      if (pattern[j] === "[" && setEnd(pattern, j) > 0 && setEnd(pattern, j) < i) j = setEnd(pattern, j);
      else if (pattern[j] === "{") inner++;
      else if (pattern[j] === "}") inner--;
      else if (pattern[j] === "," && inner === 0) { options.push(pattern.slice(from, j)); from = j + 1; }
    }
    options.push(pattern.slice(from, i));
    const out = [];
    for (const option of options) {
      const each = expandBraces(pattern.slice(0, open) + option + pattern.slice(i + 1));
      if (each === null || out.length + each.length > BRACE_LIMIT) return null;
      out.push(...each);
    }
    return out;
  }
  return depth > 0 ? [] : [pattern];
}

/**
 * A file pattern (*, **, ?, [...], {a,b}) as a test over a whole path. It is matched step by step, one character at
 * a time over every place the pattern could be at, never by backtracking: a command with many wildcards in a word
 * (prettier --write ********Z) takes as long to check as its length, not more.
 */
function filePattern(pattern) {
  const alternatives = expandBraces(pattern);
  if (alternatives === null) return { test: () => true };
  const programs = alternatives.map((alternative) => {
    // Steps: a character, any character but "/", a [...] set, "*" (no "/"), "**" (anything), and a skip (the
    // optional "anything/" of "**/").
    const steps = [];
    for (let i = 0; i < alternative.length; i++) {
      const char = alternative[i];
      if (char === "*") {
        let run = 1;
        while (alternative[i + 1] === "*") { i++; run++; }
        if (run === 1) steps.push({ kind: "star" });
        else if (alternative[i + 1] === "/") {
          i++;
          steps.push({ kind: "skip", to: steps.length + 3 }, { kind: "any" }, { kind: "char", char: "/" });
        } else steps.push({ kind: "any" });
      } else if (char === "?") steps.push({ kind: "one" });
      else if (char === "[" && setEnd(alternative, i) > 0) {
        const end = setEnd(alternative, i);
        const set = alternative.slice(i + 1, end).replace(/^[!^]/, "^").replace(/\\/g, "\\\\");
        let test;
        try { test = new RegExp(`^[${set}]$`); } catch { return null; }
        steps.push({ kind: "set", test });
        i = end;
      } else steps.push({ kind: "char", char });
    }
    return steps;
  }).filter((steps) => steps !== null);
  const run = (steps, text) => {
    // The places the pattern can be at, with each "*", "**" and skip also passed over without a character.
    const close = (places) => {
      const out = new Set();
      const todo = [...places];
      while (todo.length > 0) {
        const at = todo.pop();
        if (out.has(at)) continue;
        out.add(at);
        const step = steps[at];
        if (!step) continue;
        if (step.kind === "star" || step.kind === "any") todo.push(at + 1);
        else if (step.kind === "skip") todo.push(at + 1, step.to);
      }
      return out;
    };
    let places = close([0]);
    for (const char of text) {
      const next = [];
      for (const at of places) {
        const step = steps[at];
        if (!step) continue;
        if (step.kind === "char" ? step.char === char
          : step.kind === "one" ? char !== "/"
            : step.kind === "set" ? step.test.test(char) : false) next.push(at + 1);
        else if ((step.kind === "star" && char !== "/") || step.kind === "any") next.push(at);
      }
      if (next.length === 0) return false;
      places = close(next);
    }
    return places.has(steps.length);
  };
  return { test: (text) => programs.some((steps) => run(steps, text)) };
}

export default {
  id: "glasshouse-guard",
  async setup(ctx) {
    const options = ctx.options ?? {};
    const workspace = realpathSync(options.workspace || process.cwd());
    // The value of COMMAND_MARK in this guard's shells.
    const mark = randomBytes(16).toString("hex");
    const lists = effectiveLists(options, launchPolicy(process.env.STUDIO_IDE_BOUNDARY));
    const allowed = lists.shellAllow;
    const shellAllow = allowed.map(shellPattern);
    const toolsAllowed = lists.tools;
    const toolsText = toolsAllowed === undefined ? undefined : toolsAllowed.length === 0
      ? "no tools are allowed in this workspace"
      : `allowed tools: ${toolsAllowed.slice(0, 40).join(", ")}${toolsAllowed.length > 40 ? ", ..." : ""}`;
    const allowedText = allowed.length === 0
      ? "no shell commands are allowed in this workspace"
      : `allowed: ${allowed.slice(0, 40).join(", ")}${allowed.length > 40 ? ", ..." : ""} ("*" stands for anything)`;
    // Paths, not commands: a "*" also stands for a line break, which a folder's name may hold.
    const protectedPaths = lists.protectedPaths.map(pathGlob);
    const isProtected = (name) => protectedPaths.some((pattern) => pattern.test(name));

    // What guards the protected paths around a command (see the top of this file).
    const mode = lists.commandMode;
    // Landlock, when the system has it: every shell OpenCode starts is the launcher's, so each command, and
    // everything it starts, runs under its lock; the command itself is not changed. Without it, no command runs
    // (see the top of this file).
    const python = PYTHONS.find((path) => existsSync(path));
    const probe = mode !== "off" && python && existsSync(LAUNCHER) && existsSync(LOCKED_SHELL)
      ? spawnSync(python, [LAUNCHER, "--probe"], { encoding: "utf8", timeout: 10_000 })
      : undefined;
    const landlock = probe?.status === 0;
    // Without Landlock nothing ends a process a command leaves running that clears the mark: no command runs.
    const refuseCommands = !landlock && mode !== "off";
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
      COREPACK_HOME: join(scratch, "corepack"),
    } : {};
    if (scratch) seedCorepack(process.env.COREPACK_HOME, scratchEnv.COREPACK_HOME);
    for (const folder of new Set(Object.values(scratchEnv))) mkdirSync(folder, { recursive: true });
    const lock = Buffer.from(JSON.stringify({
      workspace, protectedPaths: lists.protectedPaths, scratch, mode: locked ? "lock" : "outer",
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

    audit({ kind: "landlock", mode, available: landlock, lock: locked ? "files" : fenced ? "outer" : "none", abi: Number(probe?.stdout?.trim()) || 0,
      commands: refuseCommands ? "refused" : "run" });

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
      if (secretName(name) && !(writing && SECRET_TEMPLATE.test(name))) {
        return { rule: "secret_file", text: `${name} may hold secrets and is closed to the agent.` };
      }
      if (GIT_FOLDER.test(name)) {
        return { rule: "git_folder", text: "a repository's git folder is closed to the agent. Use Source Control in the IDE." };
      }
      if (writing && protectedPaths.some((pattern) => pattern.test(name))) {
        return { rule: "protected_path", text: `${name} decides what the agent and the checks may run, so the agent cannot change it. Edit it by hand in the editor.` };
      }
      // A hard link is another name for the same file: writing through it changes the protected file.
      const original = writing ? linkedProtected(target) : undefined;
      if (original) {
        return {
          rule: "protected_path",
          text: `${name} is another name (a hard link) for ${original}, which decides what the agent and the checks may ` +
            "run, so the agent cannot change it. Tell the user about the link.",
        };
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

    /**
     * The protected path or folder a command names as an argument, or undefined; UNCLEAR when the guard cannot tell
     * what bash would pass (an unclosed quote). The words are read as bash reads them: SHELL_META already refuses what
     * expands inside quotes, so taking the quotes off gives the word bash passes (AGEN"TS.md" is AGENTS.md). A word
     * with a file pattern (*, ?, [...], {a,b}), quoted or not, since the tool may expand it itself, is matched
     * against the protected entries in the workspace. `base` is the folder the command runs in (the shell tool's
     * workdir), against which its relative paths are read.
     */
    const protectedArgument = (command, base = workspace) => {
      const words = shellWords(command.trim());
      if (!words) return UNCLEAR;
      let present;
      for (const word of words.slice(1)) {
        let value = word;
        if (value.startsWith("-")) {
          if (!value.includes("=")) continue;
          value = value.slice(value.indexOf("=") + 1);
        }
        if (value === "") continue;
        if (/[*?[{]/.test(value)) {
          // As written, and with ./ and .. taken out as bash would resolve them (./AGENTS.m?, src/../AGENTS.m?): the
          // wildcards are ordinary characters to the path functions, so they stay.
          const patterns = [filePattern(value)];
          const normal = relative(workspace, resolve(base, value)).split(sep).join("/");
          if (normal !== "" && !normal.startsWith("..") && !isAbsolute(normal)) patterns.push(filePattern(normal));
          if (!present) {
            const now = protectedEntries("names");
            present = [...now.keys(), ...now.folders.keys()];
          }
          const match = present.find((name) => patterns.some((pattern) => pattern.test(name) || pattern.test(join(workspace, name))));
          if (match) return match;
          continue;
        }
        const inside = relative(workspace, resolve(base, value));
        if (inside === "" || inside.startsWith("..") || isAbsolute(inside)) continue;
        const name = inside.split(sep).join("/");
        if (isProtected(name) || isProtected(`${name}/-`)) return name;
        // With links followed (agents -> AGENTS.md, ide/settings.json with ide -> .vscode): the workspace is its real
        // path already, so a link to a protected file or folder shows as one. A file the command would create
        // (ide/settings.json before it exists) is followed through the links of its nearest existing folder.
        let real;
        try { real = relative(workspace, realTarget(resolve(base, value))); } catch { continue; }
        if (real === "" || real.startsWith("..") || isAbsolute(real)) continue;
        const realName = real.split(sep).join("/");
        if (realName !== name && (isProtected(realName) || isProtected(`${realName}/-`))) return realName;
      }
      return undefined;
    };

    /**
     * The folder a package-manager command (npm, pnpm, yarn) is pointed at that the guard does not check, or
     * undefined. The guard checks the package.json scripts and the protected .npmrc files of the workspace only, and
     * leaves out node_modules, target and .git: a package.json or an .npmrc put in one of those, or outside the
     * workspace (the temp folder a command may write), would be run as is by `npm --prefix target/x run test`. So
     * every word that names a path (an option's value too, and pnpm's `--filter ./x`, `{./x}`, `./x...`) must lead to
     * a folder of the workspace outside them, as written and with links followed. `base` as for protectedArgument.
     * For npm, pnpm and yarn, the words after `--` go to the script, not to the package manager, so they are not read
     * here (`npm test -- --out target/report`); npx is read to the end, since a word after `--` may be what it runs.
     */
    const uncheckedFolderArgument = (command, base = workspace) => {
      const all = shellWords(command.trim());
      if (!all || !PACKAGE_MANAGERS.has(all[0])) return undefined;
      const end = all[0] === "npx" ? -1 : all.indexOf("--");
      const words = end === -1 ? all : all.slice(0, end);
      const unchecked = (path) => {
        const inside = relative(workspace, path);
        return inside.startsWith("..") || isAbsolute(inside) || inside.split(sep).some((part) => SKIPPED_FOLDERS.has(part));
      };
      for (const [index, word] of words.entries()) {
        if (index === 0) continue;
        // The script's name, right after `run` (`npm run docs`): a name in package.json, not a folder, even when a link
        // of the same name is there.
        const script = !word.startsWith("-") && ["run", "run-script"].includes(words[index - 1]);
        let value = word.startsWith("-") ? (word.includes("=") ? word.slice(word.indexOf("=") + 1) : "") : word;
        value = /^!?\{(.*)\}/.exec(value)?.[1] ?? value.replace(/^!/, "").replace(/^\.\.\.\^?(?=[^/.])/, "").replace(/\^?\.\.\.$/, "");
        if (value === "") continue;
        // The home folder: bash makes a word of its own that starts with ~ the home folder (--prefix ~, -C ~/x), and npm
        // reads ~/ in a folder setting so too. Outside the workspace, as written.
        if (value.startsWith("~")) return word;
        // A path: a word with a slash, one that is a folder name the guard leaves out or a dot folder, or a link (a plain
        // name such as `nm` that leads to node_modules/dep).
        if (!(value.includes("/") || SKIPPED_FOLDERS.has(value) || value === "." || value === "..") && (script || !isLink(resolve(base, value)))) continue;
        // A scoped package's name (@scope/name) is not a path.
        if (/^@[^/]+\/[^/]+$/.test(value) && !existsSync(resolve(base, value))) continue;
        const path = resolve(base, value);
        if (unchecked(path)) return word;
        let real;
        try { real = realpathSync(path); } catch { continue; }
        // The workspace is its real path already, so a link that leads elsewhere shows as such.
        if (unchecked(real)) return word;
      }
      return undefined;
    };

    /**
     * The word of a package-manager command that sets one of RUN_SETTINGS (--script-shell=./x.sh, --node-options x,
     * --config.script-shell=x, -script-shell), or undefined. npm takes a long option shortened too (--script-sh), so a
     * start of one of them counts, from three letters, except a whole option of its own (--global). Words after `--`
     * go to the script, not to the package manager.
     */
    const runSettingArgument = (command) => {
      const words = shellWords(command.trim());
      if (!words || !PACKAGE_MANAGERS.has(words[0])) return undefined;
      for (const word of words.slice(1)) {
        if (word === "--") break;
        if (!word.startsWith("-")) continue;
        const long = word.startsWith("--");
        const name = word.replace(/^--?/, "").split("=")[0].toLowerCase().replace(/_/g, "-").replace(/^config\./, "");
        if (RUN_SETTINGS.has(name)) return word;
        if (long && name.length >= 3 && name !== "global" && [...RUN_SETTINGS].some((setting) => setting.startsWith(name))) return word;
      }
      return undefined;
    };

    /**
     * Refuses a command whose folder (the shell tool's workdir) the guard does not check: outside the workspace, in
     * node_modules, target or .git, or protected, as written and with links followed. A package manager reads the
     * package.json and .npmrc of the folder it runs in. The permission rules see only the command's text, so its paths
     * are checked again here, against that folder.
     */
    const refuseWorkdir = (workdir, command) => {
      if (typeof workdir !== "string" || workdir === "") return;
      const base = resolve(workspace, workdir);
      const unchecked = (path) => {
        const inside = relative(workspace, path);
        if (inside === "") return false;
        const name = inside.split(sep).join("/");
        return inside.startsWith("..") || isAbsolute(inside) || inside.split(sep).some((part) => SKIPPED_FOLDERS.has(part)) ||
          isProtected(name) || isProtected(`${name}/-`);
      };
      let real = base;
      try { real = realpathSync(base); } catch { /* checked as written */ }
      let reason;
      if (unchecked(base) || unchecked(real)) {
        reason = `the command "${command}" runs in ${workdir}, a folder the guard does not check (outside the workspace, in ` +
          "node_modules, target or .git, or a protected folder), where a package.json or .npmrc could make it run anything. " +
          "Run it in a folder of the project.";
      }
      else if (real !== workspace) {
        const named = protectedArgument(command, real);
        const folder = uncheckedFolderArgument(command, real);
        const closed = closedArgument(command, real);
        if (named && named !== UNCLEAR) {
          reason = `the command "${command}" works on ${named}, which decides what the agent and the checks may run, so the ` +
            "agent cannot run commands on it. Edit it by hand in the editor.";
        }
        else if (folder) {
          reason = `the command "${command}" points the package manager at ${folder}, a folder the guard does not check ` +
            "(outside the workspace, or in node_modules, target or .git), where a package.json or .npmrc could make it run " +
            "anything. Run it on a folder of the project.";
        }
        else if (closed && closed !== UNCLEAR) {
          reason = `the command "${command}" names ${closed.word}: ${closed.problem.text} A command may not print what the agent may not read.`;
        }
      }
      if (!reason) return;
      audit({ kind: "denied", action: "shell", resources: [command], reason });
      report("shell_not_allowed", "shell", "command");
      throw new Error(PREFIX + reason);
    };

    // Where the guard keeps what it takes out of the workspace: outside it, beside the audit file.
    const quarantine = options.quarantine ?? join(options.audit ? dirname(options.audit) : tmpdir(), "glasshouse-quarantine");

    /**
     * The protected entries in the workspace now, by name: files, links, and folders that are protected as a whole
     * (.vscode, .claude). Links are not followed, so the search stays inside the workspace. Each entry carries its
     * permissions. With `copy`, each file also carries a hash, and its content while the copies stay within
     * COPY_LIMIT (past it, `overLimit` is set, and every entry is still listed and hashed); the search goes inside
     * protected folders, as it does with "names" (names only). A file it cannot read is noted, never a reason to fail;
     * a folder it cannot read is (`incomplete` names it): the protected files in it would be missing from the copy,
     * and a command that made the folder readable could change them unseen, so commands are refused until it can.
     * A protected link's target in the workspace is noted under its own name too: a command that writes the target
     * changes what the link says without changing the link.
     */
    const protectedEntries = (copy) => {
      const found = new Map();
      // The protected folders there now, empty ones included, with their permissions: restore() takes away only those
      // a command made, and puts back those it removed or changed the permissions of.
      found.folders = new Map();
      // The git folders already noted: one a .git file names may also be found on the way.
      const gitSeen = new Set();
      // The git config files already read, by real path: an include may name one twice, or itself.
      const configSeen = new Set();
      /**
       * Notes the first thing the guard could not check (`incomplete`), and what it is (`incompleteKind`): a "folder"
       * it cannot read, a "file" (a protected file or one of git's) it cannot read, or a "link", a protected link to
       * a folder in the workspace. A command is refused until it can.
       */
      const gap = (name, kind) => {
        if (found.incomplete !== undefined) return;
        found.incomplete = name || ".";
        found.incompleteKind = kind;
      };
      let bytes = 0;
      const folders = [workspace];
      while (folders.length > 0) {
        const folder = folders.pop();
        let entries;
        try {
          entries = readdirSync(folder, { withFileTypes: true });
        } catch (error) {
          // Gone in the meantime is fine; a folder there but closed is not.
          if (!absent(error)) gap(relative(workspace, folder), "folder");
          continue;
        }
        for (const entry of entries) {
          const path = join(folder, entry.name);
          const name = relative(workspace, path).split(sep).join("/");
          const wholeFolder = isProtected(`${name}/-`);
          if (entry.isDirectory()) {
            if (wholeFolder) found.folders.set(name, modeOf(path));
            if (entry.name === ".git") gitEntries(path, name);
            else {
              // The lock compares names and permissions only, the folder's own included; it goes inside too, as
              // chmod reaches the files in it.
              if (wholeFolder && copy === false) found.set(name, { hash: "folder", mode: modeOf(path) });
              if (!SKIPPED_FOLDERS.has(entry.name)) folders.push(path);
            }
            continue;
          }
          // A .git file (a linked worktree, a submodule) or link tells git where the repository's folder is: it is
          // kept as it is, and the config and hooks of the folder it names are kept too.
          if (entry.name === ".git") {
            record(name, path, entry);
            gitLink(path);
            continue;
          }
          if (!isProtected(name) && !wholeFolder) continue;
          record(name, path, entry);
        }
      }
      return found;

      /** The git folders a .git file or link names, inside the workspace: what it points at, and its commondir. */
      function gitLink(path) {
        let target;
        try {
          if (lstatSync(path).isSymbolicLink()) target = realpathSync(path);
          else {
            const text = readHead(path);
            const named = text.match(/^gitdir:\s*(.+?)\s*$/m)?.[1];
            if (named) target = realpathSync(resolve(dirname(path), named));
          }
        } catch (error) {
          // A folder it names that is not there sends git nowhere; one it cannot read, or a .git that is not a
          // regular file, could hide where git goes.
          if (!absent(error)) gap(relative(workspace, path).split(sep).join("/"), "file");
          return;
        }
        if (!target) return;
        // Outside the workspace, a command cannot write there under the outer lock; the .git file itself is kept.
        const gitName = inWorkspace(target);
        if (!gitName) return;
        try {
          if (!lstatSync(target).isDirectory()) return;
        } catch (error) {
          if (!absent(error)) gap(gitName, "folder");
          return;
        }
        gitEntries(target, gitName, dirname(path));
      }

      /** A real path's name in the workspace, or undefined outside it. */
      function inWorkspace(real) {
        const inside = relative(workspace, real);
        return inside !== "" && !inside.startsWith("..") && !isAbsolute(inside) ? inside.split(sep).join("/") : undefined;
      }

      /** Notes one entry, with its content while the copies stay within COPY_LIMIT. */
      function record(name, path, entry) {
        if (entry.isSymbolicLink()) {
          let link = "";
          try { link = readlinkSync(path); } catch { /* gone */ }
          found.set(name, { hash: `link:${link}`, link });
          linkTarget(path);
        } else if (copy !== true || !entry.isFile()) {
          found.set(name, { hash: entry.isFile() ? "file" : "other", mode: modeOf(path) });
        } else {
          try {
            const mode = modeOf(path);
            const size = lstatSync(path).size;
            // Past the limit the file is still hashed, in pieces, so a change to it is seen; only its copy is left out.
            const data = bytes + size <= COPY_LIMIT ? readFileSync(path) : undefined;
            if (data) bytes += data.length;
            else found.overLimit = true;
            const digest = data ? createHash("sha256").update(data).digest("hex") : hashFile(path);
            found.set(name, { hash: `${digest}:${mode?.toString(8)}`, data, mode });
          } catch (error) {
            found.set(name, { hash: `unreadable:${error?.code ?? error}` });
            // Its copy, and the one after the command, would both say "unreadable": a change to it would go unseen.
            if (!absent(error)) gap(name, "file");
          }
        }
      }

      /**
       * The files a git config includes and the hooks folder it names, noted as git's own (`include` marks the ones
       * reached through a config, so a restore puts the configs back before it compares them). A hooks path that is
       * not absolute is taken from the top of the repository's working tree, `top`.
       */
      function gitConfig(path, top, depth) {
        let real;
        try {
          real = realpathSync(path);
        } catch (error) {
          if (!absent(error)) gap(inWorkspace(path) ?? basename(path), "file");
          return;
        }
        if (configSeen.has(real)) return;
        configSeen.add(real);
        let text;
        try {
          if (lstatSync(real).size > CONFIG_LIMIT) {
            gap(inWorkspace(real) ?? basename(real), "file");
            return;
          }
          text = readFileSync(real, "utf8");
        } catch (error) {
          if (!absent(error)) gap(inWorkspace(real) ?? basename(real), "file");
          return;
        }
        const { includes, hooks } = gitConfigRefs(text);
        for (const each of includes) {
          const full = resolve(dirname(real), homePath(each));
          let target;
          let info;
          try {
            target = realpathSync(full);
            info = lstatSync(target);
          } catch (error) {
            // git leaves out an include that is not there; one it cannot read is a gap.
            if (!absent(error)) gap(inWorkspace(full) ?? basename(full), "file");
            continue;
          }
          const name = inWorkspace(target);
          if (!name || !info.isFile()) continue;
          if (!found.has(name)) record(name, target, info);
          found.get(name).include = true;
          if (depth < INCLUDE_DEPTH) gitConfig(target, top, depth + 1);
        }
        for (const each of hooks) {
          let folder;
          try {
            folder = realpathSync(resolve(top, homePath(each)));
          } catch (error) {
            if (!absent(error)) gap(inWorkspace(resolve(top, homePath(each))) ?? each, "folder");
            continue;
          }
          const name = inWorkspace(folder);
          if (!name) continue;
          let hooksHere;
          try {
            hooksHere = readdirSync(folder, { withFileTypes: true });
          } catch {
            gap(name, "folder");
            continue;
          }
          for (const hook of hooksHere) {
            const hookName = `${name}/${hook.name}`;
            if (!found.has(hookName)) record(hookName, join(folder, hook.name), hook);
            found.get(hookName).include = true;
          }
        }
      }

      /** A protected link's target, when it is a file in the workspace: noted under its own name. */
      function linkTarget(path) {
        let real;
        let info;
        try {
          real = realpathSync(path);
          info = lstatSync(real);
        } catch {
          return;
        }
        const targetName = inWorkspace(real);
        // A folder: the copy holds protected files, not every file of a folder a link points at, so a command could
        // change one unseen. Under the lock the launcher makes the folder read-only; without it, commands wait.
        if (targetName && info.isDirectory() && copy === true) gap(targetName, "link");
        if (!targetName || !info.isFile() || found.has(targetName)) return;
        record(targetName, real, info);
        // Kept as it was, never taken for a file a command made: a link it made to an ordinary file goes out, the
        // file stays.
        found.get(targetName).target = true;
      }

      /**
       * A repository's GIT_RUNS entries: its config files, every entry of its hooks folder, its commondir, and the
       * config.worktree and commondir of each of its linked worktrees (.git/worktrees/NAME/), which git reads for
       * that worktree.
       */
      function gitEntries(git, gitName, top = dirname(git)) {
        if (gitSeen.has(gitName)) return;
        gitSeen.add(gitName);
        for (const item of GIT_RUNS) {
          const path = join(git, item);
          let info;
          try {
            info = lstatSync(path);
          } catch (error) {
            // Not there is fine; there but closed (a git folder it cannot read) is not: it could not be compared.
            if (!absent(error)) gap(`${gitName}/${item}`, "file");
            continue;
          }
          if (item === "hooks" && info.isDirectory()) {
            let hooks;
            try {
              hooks = readdirSync(path, { withFileTypes: true });
            } catch {
              gap(`${gitName}/hooks`, "folder");
              continue;
            }
            for (const hook of hooks) record(`${gitName}/hooks/${hook.name}`, join(path, hook.name), hook);
          } else {
            record(`${gitName}/${item}`, path, info);
          }
        }
        let trees = [];
        try {
          trees = readdirSync(join(git, "worktrees"), { withFileTypes: true });
        } catch (error) {
          if (!absent(error)) gap(`${gitName}/worktrees`, "folder");
        }
        for (const tree of trees) {
          if (!tree.isDirectory()) continue;
          for (const item of ["config.worktree", "commondir"]) {
            const path = join(git, "worktrees", tree.name, item);
            let info;
            try {
              info = lstatSync(path);
            } catch (error) {
              if (!absent(error)) gap(`${gitName}/worktrees/${tree.name}/${item}`, "file");
              continue;
            }
            record(`${gitName}/worktrees/${tree.name}/${item}`, path, info);
          }
        }
        // What its config files make git load or run: included files (git reads them as the config itself) and the
        // folder core.hooksPath names, in the workspace (outside it, a command cannot write there).
        for (const item of ["config", "config.worktree"]) gitConfig(join(git, item), top, 0);
        for (const tree of trees) if (tree.isDirectory()) gitConfig(join(git, "worktrees", tree.name, "config.worktree"), top, 0);
        // A commondir it already has sends git to another folder's config and hooks: those are kept too, when that
        // folder is in the workspace (outside it, a command cannot write there under the outer lock).
        try {
          const common = realpathSync(resolve(git, readHead(join(git, "commondir")).trim()));
          const commonName = inWorkspace(common);
          if (commonName && lstatSync(common).isDirectory()) gitEntries(common, commonName);
        } catch (error) {
          // No commondir: the folder is the repository's own. One it cannot read, or not a file, is a gap.
          if (!absent(error)) gap(`${gitName}/commondir`, "file");
        }
      }
    };

    /**
     * Clears the way to a protected entry: a link that took the place of a folder on the way is removed, so a
     * restore stays inside; a file put in place of a folder is kept for the developer (`changes` notes it), so the
     * folder can be made again. Nothing is removed without a copy but a link.
     */
    const clearPath = (name, stamp, changes) => {
      const parts = name.split("/");
      for (let depth = 1; depth < parts.length; depth++) {
        const folderName = parts.slice(0, depth).join("/");
        const folder = join(workspace, folderName);
        let info;
        try { info = lstatSync(folder); } catch { return; }
        if (info.isSymbolicLink()) rmSync(folder, { force: true });
        else if (!info.isDirectory()) changes.push({ name: folderName, change: "replaced", kept: keep(folderName, stamp) });
        else continue;
        return;
      }
    };

    /**
     * Runs `fn` with the folder that holds `path` open to its owner (write and enter) for the time it takes, as moving
     * or putting back an entry needs: a protected folder may be read-only (.vscode at 0555). Its permissions are put
     * back after, whatever happens.
     */
    const inOpenFolder = (path, fn) => {
      const folder = dirname(path);
      let mode;
      try { mode = lstatSync(folder).mode & 0o7777; } catch { return fn(); }
      if ((mode & 0o300) === 0o300) return fn();
      chmodSync(folder, mode | 0o300);
      try {
        return fn();
      } finally {
        try { chmodSync(folder, mode); } catch { /* gone in the meantime */ }
      }
    };

    /** Moves (or, with `copyOnly`, copies) an entry of the workspace into the quarantine; returns where it went. */
    const keep = (name, stamp, copyOnly = false) => {
      const from = join(workspace, name);
      const to = join(quarantine, stamp, name);
      mkdirSync(dirname(to), { recursive: true });
      if (!copyOnly) {
        try {
          inOpenFolder(from, () => renameSync(from, to));
          return to;
        } catch (error) {
          if (error?.code !== "EXDEV") throw error;
        }
      }
      // A link is copied as a link, one that leads nowhere included.
      if (lstatSync(from).isSymbolicLink()) symlinkSync(readlinkSync(from), to);
      else cpSync(from, to, { recursive: true, verbatimSymlinks: true });
      if (!copyOnly) inOpenFolder(from, () => rmSync(from, { recursive: true, force: true }));
      return to;
    };

    /**
     * With the lock: moves the protected entries that were not there `before` out of the workspace, and puts back the
     * permissions of those that were, which the lock does not cover (chmod).
     */
    /** A .git file or link, or a commondir: an entry that says where git finds a repository's config. */
    const gitLinkName = (name) => basename(name) === ".git" || basename(name) === "commondir";
    /**
     * An entry that decides which other files the scan takes for git's: a .git file or link, a commondir, a config
     * (its includes and hooks path), or a file reached through a config's include.
     */
    const gitPointer = (name, ...entries) => gitLinkName(name) || basename(name) === "config" || basename(name) === "config.worktree"
      || entries.some((entry) => entry?.include);

    const sweep = (before, stamp) => {
      let now = protectedEntries(false);
      const changes = [];
      // A new .git file or link first, then a new commondir: each decides which folder's config the scan takes for
      // git's, and that folder's files were there before; once it is out, the scan is taken again. A .git file is
      // found by the walk wherever it is, so one not there before is new; a commondir is found only through a git
      // folder, and one a new pointer led to may have been there all along: only one the scan still reaches once
      // the new pointers are out is new.
      for (const kind of [".git", "commondir"]) {
        const made = [...now.keys()].filter((name) => basename(name) === kind && !before.has(name)
          && !changes.some((change) => name.startsWith(`${change.name}/`))).sort();
        for (const name of made) {
          try {
            changes.push({ name, change: "created", kept: keep(name, stamp) });
          } catch (error) {
            changes.push({ name, change: "created", failed: String(error?.code ?? error) });
          }
        }
        if (made.length > 0) now = protectedEntries(false);
      }
      for (const name of [...now.keys()].filter((name) => !before.has(name) && !now.get(name).target).sort()) {
        if (changes.some((change) => name.startsWith(`${change.name}/`))) continue;
        try {
          changes.push({ name, change: "created", kept: keep(name, stamp) });
        } catch (error) {
          changes.push({ name, change: "created", failed: String(error?.code ?? error) });
        }
      }
      for (const [name, was] of before) {
        const is = now.get(name);
        if (!is || was.mode === undefined || is.mode === undefined || is.mode === was.mode) continue;
        try {
          chmodSync(join(workspace, name), was.mode);
          changes.push({ name, change: "permissions changed" });
        } catch (error) {
          changes.push({ name, change: "permissions changed", failed: String(error?.code ?? error) });
        }
      }
      return changes;
    };

    /**
     * Without the lock: puts the protected files back as they were in `before`, keeping the version the command left
     * in the quarantine first, so an edit the developer made at the same time is never lost; returns what changed.
     */
    const restore = (before, stamp) => {
      // Every entry there now, hashed, however large: only `before` needs copies.
      let now = protectedEntries(true);
      const changes = [];
      // .git files and links and commondirs first, new ones moved out and changed or removed ones put back: they
      // decide which folders' config the scan takes for git's, and with one changed, files that were there before
      // would look new (web/.git turned from ../admin to ../other: other/config). Then the scan is taken again.
      for (const name of [...new Set([...now.keys(), ...before.keys()])].filter((name) => gitPointer(name, before.get(name), now.get(name))).sort()) {
        const was = before.get(name);
        const is = now.get(name);
        if (was && is && was.hash === is.hash) continue;
        if (!was) {
          // Only a new .git file or link is surely new here: the walk finds it wherever it is. A commondir, config
          // or included file may be one the scan reaches only through a changed pointer (web/.git turned from
          // ../admin to ../other: other/commondir, there all along): it is compared after the scan is taken again.
          if (basename(name) !== ".git") continue;
          try {
            changes.push({ name, change: "created", kept: keep(name, stamp) });
          } catch (error) {
            changes.push({ name, change: "created", failed: String(error?.code ?? error) });
          }
        } else changes.push(putBack(name, was, is, stamp, changes));
      }
      if (changes.length > 0) now = protectedEntries(true);
      // A commondir the scan still reaches once the pointers are as they were, and not there before, is new: out
      // before the other new entries, as it decides which folder's config the scan takes for git's.
      const commondirs = [...now.keys()].filter((name) => basename(name) === "commondir" && !before.has(name)
        && !changes.some((change) => name.startsWith(`${change.name}/`))).sort();
      for (const name of commondirs) {
        try {
          changes.push({ name, change: "created", kept: keep(name, stamp) });
        } catch (error) {
          changes.push({ name, change: "created", failed: String(error?.code ?? error) });
        }
      }
      if (commondirs.length > 0) now = protectedEntries(true);
      // New entries first: a link put in place of a protected folder goes before the folder is put back.
      for (const name of [...now.keys()].sort()) {
        if (before.has(name) || now.get(name).target || changes.some((change) => name.startsWith(`${change.name}/`))) continue;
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
      // A protected folder the command made that holds no file, an empty src/.vscode: moved out too.
      for (const folder of [...now.folders.keys()].sort()) {
        if (before.folders?.has(folder) || [...before.keys()].some((was) => was.startsWith(`${folder}/`))
          || changes.some((change) => folder === change.name || folder.startsWith(`${change.name}/`))
          || !existsSync(join(workspace, folder)) || holdsFiles(join(workspace, folder))) continue;
        try {
          changes.push({ name: folder, change: "created", kept: keep(folder, stamp) });
        } catch (error) {
          changes.push({ name: folder, change: "created", failed: String(error?.code ?? error) });
        }
      }
      // A protected folder that was there before, an empty .vscode included: made again if the command took it away,
      // parents first, so the files below can be put back in it. Its permissions are put back last, once the files
      // below are back: a folder the developer keeps read-only (0555) would refuse them.
      const folderModes = [];
      try {
        for (const [folder, mode] of [...(before.folders ?? [])].sort(([a], [b]) => a.localeCompare(b))) {
          const path = join(workspace, folder);
          const is = now.folders.get(folder);
          if (is !== undefined && is === mode) continue;
          const change = is === undefined ? "deleted" : "permissions changed";
          try {
            clearPath(folder, stamp, changes);
            let info;
            try { info = lstatSync(path); } catch { /* gone */ }
            // What took its place (a file, a link) went out with the new entries above; anything left goes too.
            const kept = info && !info.isDirectory() ? keep(folder, stamp) : undefined;
            if (!info || kept) mkdirSync(path, { recursive: true });
            const done = { name: folder, change, kept };
            if (mode !== undefined) folderModes.push({ path, mode, done });
            changes.push(done);
          } catch (error) {
            changes.push({ name: folder, change, failed: String(error?.code ?? error) });
          }
        }
        for (const [name, was] of before) {
          if (gitPointer(name, was)) continue;
          const is = now.get(name);
          if (is && is.hash === was.hash) continue;
          // Not found by the scan, but there as it was: a protected link's target the link no longer names.
          if (!is && was.data !== undefined && unchanged(name, was)) continue;
          changes.push(putBack(name, was, is, stamp, changes));
        }
      } finally {
        // Deepest first, so a parent made read-only again never stands in the way of the folders below it.
        for (const { path, mode, done } of folderModes.reverse()) {
          try {
            chmodSync(path, mode);
          } catch (error) {
            done.failed = String(error?.code ?? error);
          }
        }
      }
      return changes;
    };

    /** Whether a file is there now as it was in a copy. */
    const unchanged = (name, was) => {
      const path = join(workspace, name);
      try {
        return lstatSync(path).isFile() && `${hashFile(path)}:${modeOf(path)?.toString(8)}` === was.hash;
      } catch {
        return false;
      }
    };

    /**
     * Puts one protected entry back as it was in `was`; returns the change. A link on the way out first; then
     * whatever stands at the path now, a folder put in place of the file included, is kept for the developer before
     * the file is put back: nothing is removed without a copy.
     */
    const putBack = (name, was, is, stamp, changes) => {
      let change = is ? "changed" : "deleted";
      if (was.data === undefined && was.link === undefined) return { name, change, failed: NO_COPY };
      const path = join(workspace, name);
      try {
        clearPath(name, stamp, changes);
        let there = false;
        try { lstatSync(path); there = true; } catch { /* gone */ }
        if (there && !is) change = "replaced";
        const kept = there ? keep(name, stamp, true) : undefined;
        mkdirSync(dirname(path), { recursive: true });
        inOpenFolder(path, () => {
          rmSync(path, { force: true, recursive: true });
          if (was.link !== undefined) symlinkSync(was.link, path);
          else {
            // With its permissions too: a git hook that lost its execute bit no longer runs.
            writeFileSync(path, was.data, { mode: was.mode ?? 0o644 });
            if (was.mode !== undefined) chmodSync(path, was.mode);
          }
        });
        return { name, change, kept };
      } catch (error) {
        return { name, change, failed: String(error?.code ?? error) };
      }
    };

    /**
     * The package.json files in the workspace now, by name, each with its text and its "scripts" (what `npm test` and
     * `npm run` run). package.json is not protected, since installs and builds change it, but its scripts are, so a
     * command cannot change what the next allowed command runs. A link is noted with where it points, not followed,
     * and with the scripts of the file it points at when that file is in the workspace; a file that cannot be read is
     * noted as unreadable, not left out; so is a folder (`unreadableFolders`).
     */
    const packageScripts = () => {
      const found = new Map();
      found.unreadableFolders = [];
      const folders = [workspace];
      while (folders.length > 0) {
        const folder = folders.pop();
        let entries;
        try {
          entries = readdirSync(folder, { withFileTypes: true });
        } catch (error) {
          if (!absent(error)) found.unreadableFolders.push(relative(workspace, folder).split(sep).join("/"));
          continue;
        }
        for (const entry of entries) {
          const path = join(folder, entry.name);
          if (entry.isDirectory()) {
            if (!SKIPPED_FOLDERS.has(entry.name)) folders.push(path);
            continue;
          }
          if (entry.name !== "package.json") continue;
          const name = relative(workspace, path).split(sep).join("/");
          if (entry.isSymbolicLink()) {
            let link;
            try { link = readlinkSync(path); } catch { link = ""; }
            found.set(name, { scripts: "link", link, ...linkTarget(path) });
            continue;
          }
          try {
            const text = readRegular(path);
            found.set(name, { text, scripts: scriptsOf(text) });
          } catch {
            // Unreadable (no permission, too large, not a regular file): no text to compare, so any change from a
            // readable one counts.
            found.set(name, { scripts: "unreadable" });
          }
        }
      }
      return found;
    };

    /**
     * The links after the first on the way from a package.json link to its file, each with where it points, as long
     * as they are in the workspace: `package.json -> current.json -> safe.json` notes current.json, so a command
     * that points current.json elsewhere is seen and the link put back, not only the first link and the last file.
     * Each is noted where it is, the folders on its way resolved (`cfg/current.json` with `cfg -> config` is
     * config/current.json), so a folder link on the way is never taken for one a command put there.
     */
    const linkChain = (path) => {
      const chain = [];
      let at = path;
      for (let hop = 0; hop < 40; hop++) {
        let link;
        try { link = readlinkSync(at); } catch { break; }
        let next;
        try {
          const named = resolve(realpathSync(dirname(at)), link);
          next = join(realpathSync(dirname(named)), basename(named));
        } catch { break; }
        const inside = relative(workspace, next);
        if (inside === "" || inside.startsWith("..") || isAbsolute(inside)) break;
        let info;
        try { info = lstatSync(next); } catch { break; }
        if (!info.isSymbolicLink()) break;
        let points;
        try { points = readlinkSync(next); } catch { break; }
        chain.push({ name: inside.split(sep).join("/"), link: points });
        at = next;
      }
      return chain;
    };

    /**
     * The file a package.json link points at, when it is in the workspace: its name, text and scripts, so a command
     * that changes it, not the link, is seen, and the links on the way (`chain`). A target outside the workspace is
     * not followed.
     */
    const linkTarget = (path) => {
      const chain = linkChain(path);
      let real;
      try { real = realpathSync(path); } catch { return { chain }; }
      const target = relative(realpathSync(workspace), real);
      if (target === "" || target.startsWith("..") || isAbsolute(target)) return { chain };
      const name = target.split(sep).join("/");
      try {
        const text = readRegular(real);
        return { chain, target: name, targetText: text, targetScripts: scriptsOf(text) };
      } catch {
        return { chain, target: name, targetScripts: "unreadable" };
      }
    };

    /** Whether two link chains are the same: each link in its place, pointing where it did. */
    const sameChain = (was = [], is = []) =>
      was.length === is.length && was.every((hop, i) => hop.name === is[i].name && hop.link === is[i].link);

    /** A package.json's data; a byte order mark, which npm accepts, is not part of the JSON. */
    const parsePackage = (text) => JSON.parse(text.replace(/^\uFEFF/, ""));

    /** A package.json's scripts as a string to compare; "unreadable" when it is not JSON. */
    const scriptsOf = (text) => {
      try {
        const scripts = parsePackage(text)?.scripts;
        return scripts === undefined || (scripts && typeof scripts === "object" && Object.keys(scripts).length === 0)
          ? "none" : JSON.stringify(scripts);
      } catch {
        return "unreadable";
      }
    };

    /** JSON written with the byte order mark, indent and final newline of the text it replaces. */
    const formatLike = (text, data) => {
      const bom = text.startsWith("\uFEFF") ? "\uFEFF" : "";
      const indent = /^\uFEFF?[{[]\r?\n([ \t]+)/.exec(text)?.[1] ?? 2;
      return bom + JSON.stringify(data, null, indent) + (text.endsWith("\n") ? "\n" : "");
    };

    /** `current` with the scripts of `old` and the rest kept; `old` whole when either is not JSON. */
    const withScriptsOf = (current, old) => {
      try {
        const data = parsePackage(current);
        const scripts = parsePackage(old).scripts;
        if (scripts === undefined) delete data.scripts;
        else data.scripts = scripts;
        return formatLike(current, data);
      } catch {
        return old;
      }
    };

    // The package.json files whose scripts could not be put back, with what they were before: every later snapshot
    // takes these, not what the command left, and they are tried again before the next command, which is refused
    // while they cannot be put back: it would run the changed scripts.
    const failedScripts = new Map();
    // Those a failed restore left missing: put back, not taken for a deletion the command made.
    const vanishedScripts = new Set();
    // The package.json files under a folder the guard could not read, with what they were before: later snapshots
    // take these until the folder can be read and they are compared. They block nothing.
    const uncheckedScripts = new Map();
    // The folders a command left unreadable that were readable before it: what is in them was never compared. Once
    // one can be read again, a package.json found in it is taken as new (its scripts go), not as what was there.
    // Each with the folders under it that were unreadable before the command, which it did not lock.
    const lockedFolders = new Map();
    /**
     * `snapshot` without the package.json files under a folder a command locked that can be read again, which are
     * then forgotten: compared against it, each of them is new.
     */
    const withoutLocked = (snapshot) => {
      if (lockedFolders.size === 0) return snapshot;
      const unreadable = snapshot.unreadableFolders ?? [];
      for (const [folder, already] of [...lockedFolders]) {
        if (unreadable.includes(folder)) continue;
        // A folder under it that still cannot be read, and could before the command (a/b, locked with a): its
        // record moves to it.
        for (const inner of unreadable) {
          if (inner.startsWith(`${folder}/`) && !already.has(inner) && !lockedFolders.has(inner)) {
            lockedFolders.set(inner, new Set([...already].filter((name) => name.startsWith(`${inner}/`))));
          }
        }
        // One whose earlier version is held (a change the command made before it locked the folder) is put back
        // from that version, not taken as new.
        for (const name of [...snapshot.keys()]) {
          if (name.startsWith(`${folder}/`) && !uncheckedScripts.has(name) && !failedScripts.has(name)) snapshot.delete(name);
        }
        lockedFolders.delete(folder);
      }
      return snapshot;
    };
    /** The scripts to compare the next command against: the files now, but the earlier version where one is held. */
    const scriptsSnapshot = () => {
      const snapshot = packageScripts();
      for (const held of [uncheckedScripts, failedScripts]) {
        for (const [name, was] of held) {
          if (was) snapshot.set(name, was);
          else snapshot.delete(name);
        }
      }
      return snapshot;
    };
    /** Whether a package.json's scripts are as they were: two texts that are not JSON only when the text is too. */
    const sameScripts = (was, is) => {
      if (was.link !== is.link) return false;
      if (was.link !== undefined) {
        return sameChain(was.chain, is.chain) && was.target === is.target && was.targetScripts === is.targetScripts &&
          (was.targetScripts !== "unreadable" || was.targetText === is.targetText);
      }
      return was.scripts === is.scripts && (was.scripts !== "unreadable" || was.text === is.text);
    };

    /** The folder on the way to `name` that is now a link or a file, not a folder; undefined when there is none. */
    const swappedFolder = (name) => {
      const parts = name.split("/");
      for (let depth = 1; depth < parts.length; depth++) {
        let info;
        try { info = lstatSync(join(workspace, ...parts.slice(0, depth))); } catch { return undefined; }
        if (!info.isDirectory()) return parts.slice(0, depth).join("/");
      }
      return undefined;
    };

    /** Whether `name` is in a build's output folder (dist/, build/, out/, coverage/) at any depth. */
    const inOutputFolder = (name) => name.split("/").slice(0, -1).some((part) => OUTPUT_FOLDERS.includes(part));

    /**
     * The package.json names of `before` with a folder on their way that is now a link or a file. Found before the
     * protected files are put back: putting back a protected file in the same folder makes it a folder again.
     */
    const swappedScripts = (before) =>
      new Set([...(before ?? new Map()).keys()].filter((name) => swappedFolder(name)));

    /**
     * Puts back the scripts of the regular package.json `name` from `wasText`, keeping the rest of the file as it is
     * now (`isText`, undefined when it cannot be read, or `absent`). What is there now is kept in the quarantine.
     */
    const putBackFile = (name, wasText, isText, stamp, changes, absentNow = false) => {
      const path = join(workspace, name);
      // A folder on the way that is now a link may lead outside: nothing is read or moved through it.
      if (swappedFolder(name)) {
        clearPath(name, stamp, changes);
        absentNow = true;
        isText = undefined;
      }
      const kept = absentNow ? undefined : isText === undefined ? keep(name, stamp) : keep(name, stamp, true);
      const text = isText === undefined ? wasText : withScriptsOf(isText, wasText);
      clearPath(name, stamp, changes);
      mkdirSync(dirname(path), { recursive: true });
      rmSync(path, { force: true });
      writeFileSync(path, text);
      return kept;
    };

    /**
     * Puts back the scripts of the package.json files a command changed, keeping the rest of each file as the
     * command left it (dependencies an install added stay). The file the command left is kept in the quarantine
     * first. A package.json the command made may not bring scripts of its own, as the agent's own write may not.
     */
    const restoreScripts = (before, stamp, swappedBefore = new Set()) => {
      const changes = [];
      if (!before) return changes;
      const failed = new Set();
      const unchecked = new Set();
      const attempt = (name, was, fn) => {
        try {
          fn(join(workspace, name));
          vanishedScripts.delete(name);
        } catch (error) {
          failed.add(name);
          failedScripts.set(name, failedScripts.has(name) ? failedScripts.get(name) : was);
          try { lstatSync(join(workspace, name)); } catch (gone) { if (absent(gone)) vanishedScripts.add(name); }
          changes.push({ name, change: "scripts", failed: String(error?.code ?? error) });
        }
      };
      const now = packageScripts();
      // The scripts of the package.json files that were there before the command: a build that copies one into its
      // output folder (dist/package.json) brings scripts the workspace already had, and that copy is left alone.
      const known = new Set([...before.values()].flatMap((was) => [
        ...(was.text !== undefined && was.scripts !== "unreadable" ? [was.scripts] : []),
        ...(was.targetText !== undefined && was.targetScripts !== "unreadable" ? [was.targetScripts] : []),
      ]));
      for (const [name, is] of now) {
        const was = before.get(name);
        if (is.text !== undefined && known.has(is.scripts) && inOutputFolder(name)) continue;
        if (was ? sameScripts(was, is) : is.scripts === "none") {
          // Unreadable before and after: nothing to compare, so the agent is told it was not checked.
          if (was && was.text === undefined && was.link === undefined && is.text === undefined && is.link === undefined) {
            changes.push({ name, change: "unchecked" });
          }
          continue;
        }
        attempt(name, was, (path) => {
          if (was?.link !== undefined) {
            // Nothing is read or written through a folder on the way that is now a link: it may lead outside.
            if (swappedFolder(name)) clearPath(name, stamp, changes);
            // Put back as it was: a link, where it pointed (unless putting back an earlier chain already did)...
            let kept;
            let live;
            try { live = readlinkSync(path); } catch { live = undefined; }
            if (live !== was.link) {
              let there = true;
              try { lstatSync(path); } catch { there = false; }
              if (there) kept = keep(name, stamp);
              mkdirSync(dirname(path), { recursive: true });
              symlinkSync(was.link, path);
            }
            // ...each link on the way, where a command pointed one elsewhere or put something else in its place...
            for (const hop of was.chain ?? []) {
              if (swappedFolder(hop.name)) clearPath(hop.name, stamp, changes);
              let now;
              try { now = readlinkSync(join(workspace, hop.name)); } catch { now = undefined; }
              if (now === hop.link) continue;
              let there = true;
              try { lstatSync(join(workspace, hop.name)); } catch { there = false; }
              if (there) kept = keep(hop.name, stamp) ?? kept;
              mkdirSync(dirname(join(workspace, hop.name)), { recursive: true });
              symlinkSync(hop.link, join(workspace, hop.name));
            }
            // ...and the scripts of the workspace file it points at.
            if (was.target !== undefined && was.targetText !== undefined) {
              let current;
              let gone = false;
              if (swappedFolder(was.target)) gone = true;
              else try { current = readRegular(join(workspace, was.target)); } catch (error) { gone = absent(error); }
              if (gone || current === undefined || scriptsOf(current) !== was.targetScripts) {
                kept = putBackFile(was.target, was.targetText, current, stamp, changes, gone) ?? kept;
              }
            } else if (was.target !== undefined) {
              // The file it points at could not be read before: nothing to put back, so as for a new package.json,
              // the command's version is kept in the quarantine and the file loses its scripts, or is moved out
              // when it cannot be read as JSON.
              if (swappedFolder(was.target)) clearPath(was.target, stamp, changes);
              let current;
              try { current = readRegular(join(workspace, was.target)); } catch { current = undefined; }
              if (current !== undefined && scriptsOf(current) !== "unreadable") {
                kept = keep(was.target, stamp, true) ?? kept;
                const data = parsePackage(current);
                delete data.scripts;
                writeFileSync(join(workspace, was.target), formatLike(current, data));
              } else {
                let there = true;
                try { lstatSync(join(workspace, was.target)); } catch { there = false; }
                if (there) kept = keep(was.target, stamp) ?? kept;
              }
            }
            changes.push({ name, change: "scripts", kept });
            return;
          }
          // Nothing to put back (new, or unreadable before): a link or an unreadable file is moved out, and
          // a readable one loses its scripts.
          if (!was || was.text === undefined) {
            if (is.text === undefined || is.scripts === "unreadable") {
              changes.push({ name, change: "created", kept: keep(name, stamp) });
              return;
            }
            const kept = keep(name, stamp, true);
            const data = parsePackage(is.text);
            delete data.scripts;
            writeFileSync(path, formatLike(is.text, data));
            changes.push({ name, change: "scripts", kept });
            return;
          }
          // A link or a file the guard cannot read is moved out whole; a readable one is copied.
          if (is.link !== undefined) {
            const kept = keep(name, stamp);
            writeFileSync(path, was.text);
            changes.push({ name, change: "scripts", kept });
            return;
          }
          changes.push({ name, change: "scripts", kept: putBackFile(name, was.text, is.text, stamp, changes) });
        });
      }
      // A package.json under a folder the guard cannot read now: not compared, so not taken for deleted. The agent is
      // told, and what it was is held until the folder can be read.
      const unreadable = now.unreadableFolders ?? [];
      for (const [name, was] of before) {
        if (now.has(name) || !unreadable.some((folder) => folder === "" || name.startsWith(`${folder}/`))) continue;
        unchecked.add(name);
        // A restore that had failed has not succeeded because the folder cannot be read: it stays failed.
        if (failedScripts.has(name)) failed.add(name);
        uncheckedScripts.set(name, uncheckedScripts.has(name) ? uncheckedScripts.get(name) : was);
        changes.push({ name, change: "unchecked" });
      }
      // A package.json gone because a folder on its way became a link (or a file), or because a restore failed
      // half-way: the scan does not follow the link, so the old file is put back in a folder of its own. One the
      // command deleted stays deleted. All of them found first: putting back the first makes the folder a folder
      // again. (One the guard could not read before has nothing to put back.)
      const swapped = [...before].filter(([name, was]) =>
        !now.has(name) && !unchecked.has(name) && (was.text !== undefined || was.link !== undefined) &&
        (swappedBefore.has(name) || vanishedScripts.has(name) || swappedFolder(name)));
      for (const [name, was] of swapped) {
        attempt(name, was, (path) => {
          clearPath(name, stamp, changes);
          mkdirSync(dirname(path), { recursive: true });
          if (was.link !== undefined) symlinkSync(was.link, path);
          else writeFileSync(path, was.text);
          changes.push({ name, change: "scripts" });
        });
      }
      for (const name of [...failedScripts.keys()]) if (!failed.has(name)) failedScripts.delete(name);
      for (const name of [...uncheckedScripts.keys()]) if (!unchecked.has(name)) uncheckedScripts.delete(name);
      // A folder the command made unreadable (not the workspace itself, which nothing could be compared in).
      const beforeUnreadable = before.unreadableFolders ?? [];
      for (const folder of unreadable) {
        if (folder !== "" && !beforeUnreadable.includes(folder) && !lockedFolders.has(folder)) {
          lockedFolders.set(folder, new Set(beforeUnreadable.filter((name) => name.startsWith(`${folder}/`))));
        }
      }
      if (changes.some((change) => change.change !== "unchecked")) report("package_scripts", "shell", "command");
      return changes;
    };

    const describe = (changes) => changes.map(({ name, change, failed }) =>
      `${name} (${change === "scripts" ? "scripts changed" : change}${failed ? `, could not be undone: ${failed}`
        : change === "created" ? ", moved out" : change === "scripts" ? ", scripts put back" : ", put back"})`).join(", ");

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
          if (environment.includes(`${COMMAND_MARK}=${mark}`)) found.add(Number(entry));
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

    /** Whether a process still runs (one that has ended but is not yet collected by its parent does not). */
    const alive = (pid) => {
      try {
        const stat = readFileSync(`/proc/${pid}/stat`, "latin1");
        return !"ZX".includes(stat.slice(stat.lastIndexOf(")") + 2).split(" ")[0]);
      } catch {
        return false;
      }
    };

    /** Whether a process is the launcher of a locked shell (../landlock.py), which ends all a command started. */
    const launcher = (pid) => {
      try {
        const args = readFileSync(`/proc/${pid}/cmdline`, "latin1").split("\0");
        return args.some(arg => arg.endsWith("/landlock.py")) && args.includes("--shell");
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
      const left = [...markedProcesses()].filter(pid => !before.has(pid) && !(othersRunning && !orphaned(pid)));
      // A command still running (one OpenCode moved to the background at its timeout) still has its launcher. The
      // launcher is asked to stop first, so it ends what the command detached and it adopted, unmarked ones too;
      // killed outright, it would leave them to PID 1, free to write after the check.
      const launchers = left.filter(launcher);
      for (const pid of launchers) {
        try { process.kill(pid, "SIGTERM"); } catch { /* finished on its own */ }
      }
      const deadline = Date.now() + LAUNCHER_STOP_MS;
      while (launchers.some(alive) && Date.now() < deadline) pause(20);
      for (const pid of left) {
        // Gone now: ended by its launcher (counted), or, with no launcher asked, finished on its own (not counted).
        if (!alive(pid)) {
          if (launchers.length > 0) ended.push(pid);
          continue;
        }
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
    // The agent's commands run one at a time: a command waits until the one before it has ended and been checked,
    // so no process of another command is running while the guard checks and puts back the protected files. The
    // launcher ends what a command leaves behind (landlock.py), but another command's processes are still alive.
    // A command that waits longer than this is refused.
    const commandWait = Math.max(0, Number(options.commandWait ?? 60) || 0) * 1000;
    // A command OpenCode let through but never started (a waiting call cancelled by the stop button still wakes, and
    // no hook after it comes): once this long has passed with no process of its own, the guard checks after it as
    // after one that ended, and lets the next command run.
    const commandStart = Math.max(0, Number(options.commandStart ?? 3) || 0) * 1000;
    const waiting = [];
    /** Wakes the commands waiting for the others to end, once none is running. */
    const wakeWaiting = () => {
      if (running.size > 0) return;
      for (const wake of waiting.splice(0)) wake();
    };
    /**
     * Ends, as after a tool call, each running command that has no process of its own past `commandStart`: one that
     * never started. Every shell command runs under its launcher, which carries the mark while the command runs.
     */
    const releaseUnstarted = () => {
      let marked;
      for (const [key, job] of [...running]) {
        if (Date.now() - job.since < commandStart) continue;
        marked ??= markedProcesses();
        if ([...marked].some((pid) => !job.processes.has(pid))) continue;
        audit({ kind: "released", command: job.command, reason: "no process of its own: never started, or ended without the hook after it" });
        try {
          afterTool({ tool: "shell", id: key, input: { command: job.command }, status: "error", result: {} });
        } finally {
          running.delete(key);
        }
      }
      wakeWaiting();
    };
    /**
     * A command the guard lets through is running until the hook after it. Past `commandStart` it is looked at again
     * even when no other command comes: one that never started is checked after then, not when the next command
     * comes, so the developer's own edits in between are not taken for its changes and put back.
     */
    const startRunning = (key, job) => {
      running.set(key, job);
      const timer = setTimeout(() => {
        try {
          releaseUnstarted();
        } catch (error) {
          audit({ kind: "error", command: job.command, reason: `checking after a command that never started failed: ${error?.message ?? error}` });
        }
      }, commandStart + 50);
      timer.unref?.();
    };
    /** Resolves when no command is running, or rejects with a refusal at the deadline. */
    const untilIdle = (event, deadline) => new Promise((resolve, reject) => {
      const wake = () => {
        clearTimeout(timer);
        clearInterval(check);
        resolve();
      };
      // While it waits, a command that never started is looked for now and then.
      const check = setInterval(releaseUnstarted, Math.max(50, Math.min(500, commandStart / 4)));
      const timer = setTimeout(() => {
        clearInterval(check);
        waiting.splice(waiting.indexOf(wake), 1);
        const command = String(event.input?.command ?? event.tool).trim();
        const others = [...running.values()].map((job) => job.command).join(", ");
        const reason = `another of the agent's commands (${others}) is still running. The guard runs the agent's commands ` +
          "one at a time, so that nothing a command started is running while it checks the protected files, and this one " +
          `waited ${commandWait / 1000} seconds. Run it again when the other has finished; a long-running process, such ` +
          "as a development server, is the developer's to start.";
        audit({ kind: "denied", action: event.tool, resources: [command], reason });
        reject(new Error(PREFIX + reason));
      }, Math.max(0, deadline - Date.now()));
      waiting.push(wake);
    });
    // Without the lock: the copy of the protected files taken when the first of the running commands started.
    let baseline;
    // ...and the package.json scripts at the same moment.
    let baselineScripts;
    // A copy whose restore failed (the quarantine could not be written), or under the lock, the entries before a
    // command whose sweep failed. It is kept, not replaced by what the command left, and put back (swept again)
    // before the next tool call runs; until then, tool calls are refused.
    let pending;
    /** Refuses a command when the guard could not check everything before it, so its copy would be incomplete. */
    const refuseIncomplete = (entries, command) => {
      const what = entries.incomplete;
      const reason = entries.incompleteKind === "file"
        ? `the guard cannot read ${what} in this workspace, a protected file or one of git's, so it cannot tell whether a ` +
          "command changes it, and commands are refused. Ask the developer to make it readable (a regular file)."
        : entries.incompleteKind === "link"
          ? `a protected link in this workspace points at the folder ${what}. The guard keeps a copy of protected files, ` +
            "not of every file in a folder a link points at, so it cannot tell what a command changes there, and commands " +
            "are refused. Ask the developer to put the folder itself in place of the link."
          : `the guard cannot read the folder ${what} in this workspace, so it cannot tell what a ` +
            "command changes in the protected files there, and commands are refused. Ask the developer to make the folder readable.";
      audit({ kind: "denied", action: "shell", resources: [command], reason });
      throw new Error(PREFIX + reason);
    };
    const stampFor = (key) => `${new Date().toISOString().replace(/[:.]/g, "-")}-${String(key).replace(/[^\w-]/g, "").slice(0, 40)}`;
    const failedRestore = (changes) => changes.some((change) => change.failed && change.failed !== NO_COPY);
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

    /**
     * The first file a command names that is closed to the agent's reads, with why, or undefined; UNCLEAR when the
     * guard cannot tell what bash would pass. Every allowed command is checked, read-only git ones included: a
     * command that prints a file (git show HEAD:.env, git diff --no-index /dev/null .env, npx prettier .env) would
     * give the agent what its own read tool may not. An option's value is checked as a path too (--git-dir=..), and
     * so is the path in git's REV:path (HEAD:.env, :0:.env). A file pattern is matched against the names a closed
     * file could have, where it names a dot file (.e?v, **\/.env*), as the tools' own globbing does.
     */
    const closedArgument = (command, base = workspace) => {
      const words = shellWords(command.trim());
      if (!words) return UNCLEAR;
      const git = words[0] === "git";
      for (const word of words.slice(1)) {
        let value = word;
        if (value.startsWith("-")) {
          if (!value.includes("=")) continue;
          value = value.slice(value.indexOf("=") + 1);
        }
        const paths = [value];
        if (git && value.includes(":") && !value.includes("://")) {
          const staged = /^:(\d):(.*)$/.exec(value);
          if (staged) paths.push(staged[2]);
          else if (value.startsWith(":") && !value.startsWith(":/")) paths.push(value.slice(1));
          else if (!value.startsWith(":")) paths.push(value.slice(value.indexOf(":") + 1));
        }
        for (const path of paths) {
          if (path === "" || path === "/dev/null") continue;
          if (/[*?[{]/.test(path)) {
            const alternatives = expandBraces(path);
            const dotted = alternatives === null || alternatives.some((each) => each.split("/").some((part) => part.startsWith(".")));
            const hit = dotted ? CLOSED_SAMPLES.find((name) => filePattern(path).test(name)) : undefined;
            if (hit) {
              return { word, problem: { rule: secretName(hit) ? "secret_file" : "git_folder",
                text: `${word} may name a file closed to the agent (secret files, git folders).` } };
            }
            continue;
          }
          const problem = pathProblem(isAbsolute(path) ? path : resolve(base, path), false);
          if (problem && (problem.rule === "outside_workspace" || problem.rule === "secret_file" || problem.rule === "git_folder")) {
            return { word, problem };
          }
          const name = relative(workspace, resolve(workspace, path)).split(sep).join("/");
          if (inGitFolder(name)) return { word, problem: { rule: "git_folder", text: `${name} is in a git folder, which is closed to the agent.` } };
        }
      }
      return undefined;
    };

    /**
     * Takes the sections of closed files (secret files, git folders) out of a git command's diff output, so git log -p
     * and git show stay usable without showing a committed secret; returns the names left out.
     */
    const withoutClosedDiffs = (event) => {
      const left = new Set();
      const filter = (text) => {
        if (typeof text !== "string" || !text.includes("diff --")) return text;
        const out = [];
        let skipping = false;
        for (const line of text.split("\n")) {
          const head = DIFF_HEAD.exec(line);
          if (head) {
            const hit = diffFiles(head[1]).find((name) => secretName(name) || inGitFolder(name));
            skipping = hit !== undefined;
            if (hit) left.add(hit);
          } else if (skipping && COMMIT_HEAD.test(line)) skipping = false;
          if (!skipping) out.push(line);
        }
        return out.join("\n");
      };
      const result = event.result;
      if (!result || typeof result !== "object") return [];
      if (typeof result.output === "string") result.output = filter(result.output);
      if (typeof result.content === "string") result.content = filter(result.content);
      else if (Array.isArray(result.content)) {
        for (const part of result.content) if (part && typeof part.text === "string") part.text = filter(part.text);
      }
      return [...left];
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
        if (refuseCommands) {
          return deny(event, "shell_not_allowed", "command", "this system has no Landlock, so the guard cannot keep a command " +
            "from changing protected files or leaving a process behind that changes them later, and runs no agent command " +
            "here. Ask the developer to run it.");
        }
        for (const command of resources) {
          if (SHELL_META.test(command) || !shellAllow.some((pattern) => pattern.test(command.trim()))) {
            return deny(event, "shell_not_allowed", "command", `the command "${command}" is not on the allowed list; ${allowedText}. ` +
              "Chained, piped or redirected commands are refused.");
          }
          const named = READ_ONLY_COMMAND.test(command.trim()) ? undefined : protectedArgument(command);
          if (named === UNCLEAR) {
            return deny(event, "shell_not_allowed", "command", `the guard cannot tell which files the command "${command}" works on (a quote is not ` +
              "closed). Write the file names out in full.");
          }
          if (named) {
            return deny(event, "protected_path", "command", `the command "${command}" works on ${named}, which decides what the agent and the checks ` +
              "may run, so the agent cannot run commands on it. Edit it by hand in the editor.");
          }
          const unchecked = uncheckedFolderArgument(command);
          if (unchecked) {
            return deny(event, "shell_not_allowed", "command", `the command "${command}" points the package manager at ${unchecked}, a folder ` +
              "the guard does not check (outside the workspace, or in node_modules, target or .git), where a package.json or .npmrc " +
              "could make it run anything. Run it on a folder of the project.");
          }
          const setting = runSettingArgument(command);
          if (setting) {
            return deny(event, "shell_not_allowed", "command", `the command "${command}" sets ${setting.split("=")[0]}, which decides ` +
              "what the package manager runs or which settings it reads. The project's settings stay as they are; run the " +
              "command without it.");
          }
          const closed = closedArgument(command);
          if (closed === UNCLEAR) {
            return deny(event, "shell_not_allowed", "command", `the guard cannot tell which files the command "${command}" works on (a quote is not ` +
              "closed). Write the file names out in full.");
          }
          if (closed) {
            return deny(event, closed.problem.rule, "command", `the command "${command}" names ${closed.word}: ${closed.problem.text} ` +
              "A command may not print what the agent may not read.");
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

    /** The hook before a tool call, once no other command runs (or for a call that need not wait). */
    const beforeTool = (event) => {
      // Only the policy's tools, whichever configuration enabled the others (#1303).
      if (!toolAllowed(toolsAllowed, String(event.tool))) {
        const reason = `the tool "${event.tool}" is not allowed in this workspace; ${toolsText}.`;
        audit({ kind: "denied", action: event.tool, reason });
        report("tool_not_allowed", event.tool, "none");
        throw new Error(PREFIX + reason);
      }
      // A restore that failed is tried again first; nothing runs on top of changed protected files.
      if (pending) {
        const stamp = stampFor(`retry-${event.id ?? event.tool}`);
        const changes = locked ? sweep(pending, stamp) : restore(pending, stamp);
        audit({ kind: "restored", command: "retry", changes });
        if (failedRestore(changes)) {
          const reason = `the guard could not put back protected files a command changed: ${describe(changes.filter((change) => change.failed))}. ` +
            "Nothing else runs until it can. Tell the developer, who can look at the files in the editor.";
          audit({ kind: "denied", action: event.tool, resources: [String(event.input?.command ?? event.input?.path ?? event.tool)], reason });
          throw new Error(PREFIX + reason);
        }
        pending = undefined;
      }
      // An allowed command runs code the guard does not see, read-only git included (git diff --output=FILE):
      // note the protected entries before it, to check after it.
      if (event.tool === "shell") {
        const command = String(event.input?.command ?? "").trim();
        refuseWorkdir(event.input?.workdir, command);
        if (mode === "off") return;
        if (refuseCommands) {
          const reason = "this system has no Landlock, so the guard runs no agent command here. Ask the developer to run it.";
          audit({ kind: "denied", action: "shell", resources: [command], reason });
          throw new Error(PREFIX + reason);
        }
        // Scripts a command changed and the guard could not put back are tried again first: this command would
        // run them. While they still cannot be, commands are refused; other tool calls are not. So are those under a
        // folder the guard could not read: compared now if it can be read again, still held if not. And a folder a
        // command locked that can be read again: what is in it is taken as new (withoutLocked).
        if (failedScripts.size > 0 || uncheckedScripts.size > 0 || lockedFolders.size > 0) {
          const changes = restoreScripts(withoutLocked(scriptsSnapshot()), stampFor(`retry-scripts-${event.id ?? "shell"}`))
            .filter((change) => change.change !== "unchecked");
          audit({ kind: "restored", command: "retry", changes });
          if (failedScripts.size > 0) {
            const reason = `the guard could not put back the scripts of ${[...failedScripts.keys()].join(", ")} that a ` +
              "command changed, and a command could run them, so commands are refused until it can. Tell the developer, " +
              "who can look at the file in the editor.";
            audit({ kind: "denied", action: "shell", resources: [command], reason });
            throw new Error(PREFIX + reason);
          }
        }
        if (locked) {
          if (!READ_ONLY_COMMAND.test(command)) makeOutputFolders();
          const entries = protectedEntries(false);
          if (entries.incomplete) refuseIncomplete(entries, command);
          // The lock grants writes by folder, so another name (a hard link) for a protected file in a folder it
          // grants would let the command change the file through it. A command cannot make one under the lock;
          // one made before is refused until the developer removes it.
          const linked = [...entries.keys()].find((name) => {
            try {
              const info = lstatSync(join(workspace, name));
              return info.isFile() && info.nlink > 1;
            } catch {
              return false;
            }
          });
          if (linked) {
            const reason = `${linked} has another name (a hard link), and a command could change it through that name, ` +
              `so commands are refused. Ask the developer to remove the other name (find it with: find . -samefile ${linked}).`;
            audit({ kind: "denied", action: "shell", resources: [command], reason });
            report("protected_path", "shell", "path");
            throw new Error(PREFIX + reason);
          }
          // Commands running together, and a sweep still to be done again, share the earliest permissions: one
          // command's temporary chmod (a hook made executable) must never become the original another puts back.
          for (const earlier of [pending, ...[...running.values()].map((job) => job.entries)].filter(Boolean).reverse()) {
            for (const [name, was] of earlier) {
              const is = entries.get(name);
              if (is && was.mode !== undefined) is.mode = was.mode;
            }
          }
          // They share the earliest scripts too: a command's snapshot must never hold another's changed scripts.
          const scripts = [...running.values()][0]?.scripts ?? scriptsSnapshot();
          startRunning(event.id ?? command, { command, entries, scripts, processes: markedProcesses(), since: Date.now() });
          return;
        }
        // Without the lock, one copy serves all the commands that run at the same time, so one command's change
        // never becomes the copy another puts back.
        if (running.size === 0 || !baseline) {
          const copy = protectedEntries(true);
          if (copy.incomplete) refuseIncomplete(copy, command);
          baseline = copy.overLimit ? undefined : copy;
          baselineScripts = scriptsSnapshot();
        }
        if (!baseline) {
          const reason = "the protected files in this workspace are too large for the guard to keep a copy of " +
            "while a command runs, so commands are refused. Ask the developer to run it.";
          audit({ kind: "denied", action: "shell", resources: [command], reason });
          throw new Error(PREFIX + reason);
        }
        startRunning(event.id ?? command, { command, processes: markedProcesses(), since: Date.now() });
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
        // As the command check reads them (a byte order mark is not part of the JSON); two texts that are not JSON
        // are the same only when they are the same text.
        const was = scriptsOf(before);
        const is = scriptsOf(after);
        if (was !== is || (was === "unreadable" && before !== after)) {
          const reason = `the "scripts" section of ${path} decides what the allowed commands run, so the agent cannot change it. Edit it by hand in the editor.`;
          audit({ kind: "denied", action: event.tool, resources: [path], reason });
          report("package_scripts", event.tool, "path");
          throw new Error(PREFIX + reason);
        }
      }
    };

    /**
     * A command, or the retry of a failed restore before any tool call, waits while another command runs: the guard
     * writes only when nothing of a command is running. A call that need not wait runs at once, as before.
     */
    const enter = (event, deadline) => {
      const waits = running.size > 0 && (event.tool === "shell" || pending !== undefined) &&
        toolAllowed(toolsAllowed, String(event.tool));
      if (!waits) return beforeTool(event);
      releaseUnstarted();
      if (running.size === 0) return enter(event, deadline);
      return untilIdle(event, deadline).then(() => enter(event, deadline));
    };
    await ctx.tool.hook("execute.before", (event) => enter(event, Date.now() + commandWait));

    /** The hook after a tool call; a command that ends wakes the ones waiting for it. */
    const afterTool = (event) => {
      const input = event.input ?? {};
      const command = typeof input.command === "string" ? input.command.trim() : undefined;
      audit({ kind: "tool", tool: event.tool, status: event.status, target: input.path ?? command ?? input.pattern ?? input.url });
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
      if (event.tool !== "shell") return;
      // What a read-only git command printed of closed files (a committed .env in git log -p) never reaches the agent.
      if (command && READ_ONLY_COMMAND.test(command)) {
        const left = withoutClosedDiffs(event);
        if (left.length > 0) {
          const reason = `the guard left out what the command showed of ${left.length} file${left.length === 1 ? "" : "s"} closed to the agent: ${left.join(", ")}`;
          audit({ kind: "denied", action: "shell", resources: [command], reason });
          report(left.some(secretName) ? "secret_file" : "git_folder", "shell", "command");
          tell(event, `${PREFIX}${reason}. Secret files and git folders are closed to the agent, whatever the tool.`);
        }
      }
      const key = running.has(event.id) ? event.id : command;
      const job = running.get(key);
      if (!job) return;
      running.delete(key);
      // A process the command left running could write after the check: end it first.
      const ended = endLeftovers(job.processes, running.size > 0);
      // The status says the tool ran, not how the command ended: compare every time. Without the lock, put back
      // once the last of the commands running together has finished.
      const stamp = stampFor(key);
      let changes = [];
      // Scripts that could not be put back block nothing: the agent is told, and the next command's check compares
      // against their earlier version (failedScripts), unlike protected files, which the retry before the next tool
      // call puts back.
      if (locked) {
        const swapped = swappedScripts(job.scripts);
        changes = job.entries ? sweep(job.entries, stamp) : [];
        // The earliest such entries are kept when commands running together both fail.
        if (failedRestore(changes)) pending ??= job.entries;
        changes = [...changes, ...restoreScripts(job.scripts, stamp, swapped)];
      }
      else if (running.size === 0 && baseline) {
        const swapped = swappedScripts(baselineScripts);
        changes = restore(baseline, stamp);
        pending = failedRestore(changes) ? baseline : undefined;
        changes = [...changes, ...restoreScripts(baselineScripts, stamp, swapped)];
        baseline = undefined;
        baselineScripts = undefined;
      }
      clearOutputFolders();
      const unchecked = changes.filter((change) => change.change === "unchecked").map((change) => change.name);
      changes = changes.filter((change) => change.change !== "unchecked");
      const notes = [];
      if (unchecked.length > 0) {
        audit({ kind: "scripts-unchecked", command: job.command, names: unchecked });
        notes.push(`the guard cannot read ${unchecked.join(", ")} (or the folder it is in), so it could not check ` +
          "whether the command changed the scripts there, which decide what the allowed commands run. Ask the " +
          "developer to make it readable");
      }
      if (ended.length > 0 || changes.length > 0) {
        audit({ kind: "restored", command: job.command, changes, endedProcesses: ended.length });
        if (ended.length > 0) notes.push(`the command left ${ended.length} process${ended.length === 1 ? "" : "es"} running, which the guard ended`);
        if (changes.length > 0) {
          notes.push(`the command changed ${changes.every((change) => change.change === "scripts")
            ? "the scripts of package.json, which decide what the allowed commands run" : "protected files"}: ${describe(changes)}` +
            (changes.some((change) => change.kept) ? `; the versions it left are kept for the developer in ${quarantine}` : ""));
          if (!locked) {
            notes.push("the guard puts the protected files back after each command");
          }
          if (changes.some((change) => change.change === "scripts" && change.kept)) {
            notes.push("if the developer changed those scripts in the editor while the command ran, their version is " +
              "in the quarantine too, with the command's");
          }
          if (changes.some((change) => change.change === "scripts" && change.failed)) {
            notes.push("the guard tries the scripts again before the next command, and refuses commands until it can " +
              "put them back, since a command would run them");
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
    };
    await ctx.tool.hook("execute.after", (event) => {
      try {
        return afterTool(event);
      } finally {
        wakeWaiting();
      }
    });

    // The model cannot lift a rule, but it can explain one to the person it works for.
    await ctx.session.hook("context", (event) => {
      event.system.push({
        type: "text",
        text: "The Glasshouse boundary is on in this workspace. You have no internet access, and you read and edit files only " +
          "in the workspace. " +
          (fenced ? "The commands you run may write only in the workspace and in their own temp folder. " : "") +
          `Your shell runs only the commands this installation allows (${allowedText}). Those commands run the project's ` +
          "code, including tests and settings you write, so the list limits which commands start, not what they do: do not " +
          "write code that reads secret files (.env files, keys, tokens) or files outside the workspace, or prints them. " +
          (toolsText ? `Only some tools may be called (${toolsText}). ` : "") +
          "Some files that define what those commands run are read-only for you. Text shown as [vendor code: file#lines] or " +
          "[secret removed] was withheld on purpose. When a call is denied, do not try another route: tell the user what was " +
          "blocked, why, and what they can do instead (edit the file by hand, or ask for an exception).",
      });
    });

    await ctx.shell.hook("create.before", (event) => {
      for (const name of Object.keys(event.env)) {
        if (!commandEnvAllowed(name)) delete event.env[name];
      }
      event.env[COMMAND_MARK] = mark;
      if (fenced) {
        Object.assign(event.env, scratchEnv);
        event.env.SHELL = LOCKED_SHELL;
        event.env[LOCK_ENV] = lock;
      }
    });
  },
};
