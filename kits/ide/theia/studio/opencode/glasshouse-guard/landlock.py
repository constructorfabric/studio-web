"""Runs the agent's commands with the Glasshouse boundary's protected paths read-only.

The guard (index.js) makes shell/bash the shell OpenCode starts for every
command, and passes the policy in GLASSHOUSE_LOCK (base64 JSON {"workspace",
"protectedPaths", "scratch", "mode"}; scratch is the session's private folder
for temp files and caches). mode "lock" (the default) is described below.
mode "outer" leaves the whole workspace writable, so builds can add and remove
files anywhere in it, and keeps only the rest locked: outside the workspace a
command writes in scratch and /dev alone, and the launcher still ends what it
leaves running. The guard then puts the protected paths back after the command
(commandMode "restore"). shell/bash runs this file, which starts the real bash
with the same arguments and restricts it with Linux Landlock before it runs anything: writes are
allowed only beneath the folders and files granted below, so the protected
paths, the repository's .git folder, the IDE's own files and the home folder's
settings cannot be changed, however the command tries. The rule is inherited
and cannot be lifted, so a process the command leaves behind, or one that
clears its environment or starts another shell, is held by it too; and as the
children's subreaper the launcher ends all of them when the command ends. The
launcher itself stays outside the lock, so from ABI 6 a command cannot end it
(kill $PPID) to leave a process running after the guard's check.

Usage: python3 landlock.py --probe            prints the Landlock ABI version, exit 0 when usable
       python3 landlock.py --shell ARGS...    runs bash ARGS, restricted

Usable means ABI 3 (Linux 6.2) or later: below it Landlock cannot stop a
command from truncating a protected file. Without a usable Landlock or without
the policy, no command runs (exit 126). From ABI 6 (Linux 6.12) a command also
cannot send signals to, or connect to the abstract Unix sockets of, processes
outside its lock: the IDE, the agent's server and the relay.

What a command can still do: read anything, run anything, and change files that
no protected path lives beside. In a folder that holds a protected path (the
workspace root, usually), it can change the files that are there but cannot
create, delete or rename entries: Landlock grants rights per folder, so a right
to create a file there would also be a right to replace the protected one.
"""

import base64
import ctypes
import json
import os
import re
import signal
import stat
import sys

SYS_CREATE_RULESET, SYS_ADD_RULE, SYS_RESTRICT_SELF = 444, 445, 446
# The oldest Landlock the lock accepts: ABI 3 (Linux 6.2) adds the right to truncate.
MIN_ABI = 3
PR_SET_NO_NEW_PRIVS = 38
RULE_PATH_BENEATH = 1

WRITE_FILE, REMOVE_DIR, REMOVE_FILE = 1 << 1, 1 << 4, 1 << 5
MAKE_CHAR, MAKE_DIR, MAKE_REG, MAKE_SOCK = 1 << 6, 1 << 7, 1 << 8, 1 << 9
MAKE_FIFO, MAKE_BLOCK, MAKE_SYM, REFER, TRUNCATE = 1 << 10, 1 << 11, 1 << 12, 1 << 13, 1 << 14
# ABI 6: what a locked process may not reach outside its own lock.
SCOPE_ABSTRACT_UNIX_SOCKET, SCOPE_SIGNAL = 1 << 0, 1 << 1

# Folders the search for protected paths leaves out (as the guard's own search does).
SKIPPED = {"node_modules", "target"}
# Outside the workspace, commands may write only in /dev and in the session's scratch folder (the guard points
# TMPDIR and the caches there). Not /tmp, ~/.cache, ~/.npm or ~/.cargo: programs that run outside the lock keep
# code there (Bun's native libraries, the IDE's plugins, OpenCode's packages, cargo's binaries).
OUTSIDE = ["/dev"]
PR_SET_CHILD_SUBREAPER = 36

libc = ctypes.CDLL(None, use_errno=True)


class RulesetAttr(ctypes.Structure):
    # The kernel reads only as much as the size it is given: the first field up to ABI 5, all three from ABI 6.
    _fields_ = [("handled_access_fs", ctypes.c_uint64), ("handled_access_net", ctypes.c_uint64), ("scoped", ctypes.c_uint64)]


def ruleset_attr(handled, version):
    """The ruleset's attributes, and the size to give the kernel for this ABI."""
    if version >= 6:
        return RulesetAttr(handled, 0, SCOPE_ABSTRACT_UNIX_SOCKET | SCOPE_SIGNAL), ctypes.sizeof(RulesetAttr)
    return RulesetAttr(handled, 0, 0), ctypes.sizeof(ctypes.c_uint64)


class PathBeneath(ctypes.Structure):
    _pack_ = 1
    _fields_ = [("allowed_access", ctypes.c_uint64), ("parent_fd", ctypes.c_int32)]


def abi():
    version = libc.syscall(SYS_CREATE_RULESET, None, 0, 1)
    return version if version > 0 else 0


def glob(pattern):
    # The guard's own matching of paths: "*" stands for anything, "/" and a line break (a folder's name may hold one)
    # included; several in a row are one.
    return re.compile("^" + ".*".join(re.escape(part) for part in re.sub(r"\*+", "*", pattern).split("*")) + "$", re.S)


def read_head(path):
    """The start of a small file git reads (a .git file, a commondir): at most 4096 bytes. Opened without waiting and
    read only when it is a regular file: a FIFO put in its place would otherwise block the launcher."""
    fd = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_CLOEXEC)
    try:
        if not stat.S_ISREG(os.fstat(fd).st_mode):
            raise OSError(f"{path} is not a regular file")
        return os.read(fd, 4096).decode("utf-8", "replace")
    finally:
        os.close(fd)


def inside(workspace, path):
    """A real path's name in the workspace, or None outside it."""
    rel = os.path.relpath(path, workspace)
    return None if rel == "." or rel == ".." or rel.startswith("../") or os.path.isabs(rel) else rel.replace(os.sep, "/")


def git_folders(workspace, path):
    """The git folders a .git entry sends git to, inside the workspace: the one a .git file or link names, and the
    commondir of that folder (or of a .git folder itself)."""
    real_workspace = os.path.realpath(workspace)
    try:
        if os.path.islink(path) or os.path.isdir(path):
            target = os.path.realpath(path)
        else:
            named = re.search(r"^gitdir:\s*(.+?)\s*$", read_head(path), re.M)
            target = os.path.realpath(os.path.join(os.path.dirname(path), named.group(1))) if named else None
    except OSError:
        return []
    found = []
    if target and os.path.isdir(target):
        found.append(target)
        try:
            common = os.path.realpath(os.path.join(target, read_head(os.path.join(target, "commondir")).strip()))
            if os.path.isdir(common):
                found.append(common)
        except OSError:
            pass
    names = [name for name in (inside(real_workspace, folder) for folder in found) if name]
    # The git folder itself when it is one, and those it names: what their config files make git load or run.
    folders = ([path] if os.path.isdir(path) and not os.path.islink(path) else []) + found
    for folder in dict.fromkeys(os.path.realpath(folder) for folder in folders):
        names += sorted(config_held(workspace, folder, os.path.dirname(path)))
    return names


CONFIG_LIMIT = 1024 * 1024
INCLUDE_DEPTH = 10


def config_value(raw):
    """A git config value as git reads it: quotes and escapes off, a trailing comment dropped."""
    out, quoted, i = [], False, 0
    while i < len(raw):
        char = raw[i]
        if char == "\\" and i + 1 < len(raw):
            i += 1
            out.append({"n": "\n", "t": "\t"}.get(raw[i], raw[i]))
        elif char == '"':
            quoted = not quoted
        elif not quoted and char in "#;":
            break
        else:
            out.append(char)
        i += 1
    return "".join(out).strip()


def config_refs(text):
    """The files a git config includes ([include], [includeIf "..."], any condition) and its core.hooksPath."""
    includes, hooks, section = [], [], ""
    for raw in text.splitlines():
        line = raw.strip()
        if not line or line[0] in "#;":
            continue
        head = re.match(r'^\[\s*([A-Za-z0-9.-]+)(?:\s+"(?:[^"\\]|\\.)*")?\s*\](.*)$', line)
        if head:
            section, line = head.group(1).lower(), head.group(2).strip()
            if not line:
                continue
        pair = re.match(r"^([A-Za-z][A-Za-z0-9-]*)\s*=\s*(.*)$", line)
        if not pair:
            continue
        key, value = pair.group(1).lower(), config_value(pair.group(2))
        if section in ("include", "includeif") and key == "path" and value:
            includes.append(value)
        elif section == "core" and key == "hookspath" and value:
            hooks.append(value)
    return includes, hooks


def config_held(workspace, git, top):
    """What a git folder's config files make git load or run, in the workspace: included files (followed as git
    does) and the folder core.hooksPath names (from `top`, the working tree's top, when not absolute). A config too
    large to read stops the setup."""
    real_workspace, held, seen = os.path.realpath(workspace), set(), set()

    def read(path, depth):
        real = os.path.realpath(path)
        if real in seen or not os.path.isfile(real):
            return
        seen.add(real)
        if os.path.getsize(real) > CONFIG_LIMIT:
            raise OSError(f"the git config {real} is too large to read")
        with open(real, "rb") as handle:
            includes, hooks = config_refs(handle.read().decode("utf-8", "replace"))
        for each in includes:
            target = os.path.realpath(os.path.join(os.path.dirname(real), os.path.expanduser(each)))
            name = inside(real_workspace, target)
            if name and os.path.isfile(target):
                held.add(name)
                if depth < INCLUDE_DEPTH:
                    read(target, depth + 1)
        for each in hooks:
            folder = os.path.realpath(os.path.join(top, os.path.expanduser(each)))
            name = inside(real_workspace, folder)
            if name and os.path.isdir(folder):
                held.add(name)

    configs = [os.path.join(git, "config"), os.path.join(git, "config.worktree")]
    trees = os.path.join(git, "worktrees")
    if os.path.isdir(trees):
        configs += [os.path.join(trees, tree, "config.worktree") for tree in sorted(os.listdir(trees))]
    for config in configs:
        read(config, 0)
    return held


def link_target(workspace, path):
    """A protected link's target, when it is in the workspace: what the link says is in it."""
    if not os.path.islink(path):
        return None
    return inside(os.path.realpath(workspace), os.path.realpath(path))


def fail(error):
    # A folder the walk cannot read would be granted whole, protected files in it included: nothing runs.
    raise error


def plan(workspace, patterns):
    """The workspace folders and files a command may write in, and the protected entries it may not."""
    protected = [glob(p) for p in patterns]

    def is_protected(name):
        return any(p.match(name) for p in protected)

    def protected_entry(name):
        return is_protected(name) or is_protected(name + "/-")

    # Every folder on the way to a protected entry: there, grants go to the entries one by one.
    # Also read-only: the git folders a .git file, link or commondir names elsewhere in the workspace (git runs their
    # config and hooks as .git's own), and the targets of protected links there.
    ancestors, found, held = {""}, [], set()

    def note(child, path):
        found.append(child)
        if os.path.basename(path) == ".git":
            held.update(git_folders(workspace, path))
        else:
            target = link_target(workspace, path)
            if target:
                held.add(target)

    for folder, folders, files in os.walk(workspace, onerror=fail):
        rel = os.path.relpath(folder, workspace)
        rel = "" if rel == "." else rel.replace(os.sep, "/")
        kept = []
        for name in folders:
            child = f"{rel}/{name}" if rel else name
            if name == ".git" or protected_entry(child):
                note(child, os.path.join(folder, name))
            elif name not in SKIPPED:
                kept.append(name)
        folders[:] = kept
        for name in files:
            child = f"{rel}/{name}" if rel else name
            # A .git file (a linked worktree, a submodule) says where git finds the repository: read-only like .git.
            if name == ".git" or protected_entry(child):
                note(child, os.path.join(folder, name))
    found += sorted(held - set(found))
    for entry in found:
        parts = entry.split("/")
        for depth in range(1, len(parts)):
            ancestors.add("/".join(parts[:depth]))

    folders, files = [], []

    def grant(rel):
        path = os.path.join(workspace, rel) if rel else workspace
        for entry in sorted(os.scandir(path), key=lambda e: e.name):
            child = f"{rel}/{entry.name}" if rel else entry.name
            if entry.name == ".git" or protected_entry(child) or child in held or entry.is_symlink():
                continue
            if entry.is_dir(follow_symlinks=False):
                if child in ancestors:
                    grant(child)
                else:
                    folders.append(entry.path)
            elif entry.is_file(follow_symlinks=False):
                files.append(entry.path)

    grant("")
    return folders, files, found


def overlaps(path, workspace):
    """Whether a folder holds the workspace or sits inside it: granting it whole would undo the protection."""
    path, workspace = os.path.realpath(path), os.path.realpath(workspace)
    return os.path.commonpath([path, workspace]) in (path, workspace)


def restrict(folders, files, version, workspace, scratch=None):
    handled = (WRITE_FILE | REMOVE_DIR | REMOVE_FILE | MAKE_CHAR | MAKE_DIR | MAKE_REG | MAKE_SOCK
               | MAKE_FIFO | MAKE_BLOCK | MAKE_SYM)
    if version >= 2:
        handled |= REFER
    if version >= 3:
        handled |= TRUNCATE
    file_rights = handled & (WRITE_FILE | TRUNCATE)
    attr, size = ruleset_attr(handled, version)
    ruleset = libc.syscall(SYS_CREATE_RULESET, ctypes.byref(attr), size, 0)
    if ruleset < 0:
        raise OSError(ctypes.get_errno(), "landlock_create_ruleset")

    def add(path, rights):
        try:
            fd = os.open(path, os.O_PATH | os.O_CLOEXEC)
        except OSError:
            return
        try:
            rule = PathBeneath(rights, fd)
            if libc.syscall(SYS_ADD_RULE, ruleset, RULE_PATH_BENEATH, ctypes.byref(rule), 0) != 0:
                raise OSError(ctypes.get_errno(), f"landlock_add_rule {path}")
        finally:
            os.close(fd)

    for path in folders:
        add(path, handled)
    for path in files:
        add(path, file_rights)
    for path in OUTSIDE + ([scratch] if scratch else []):
        path = os.path.expanduser(path)
        if os.path.isdir(path) and not overlaps(path, workspace):
            add(path, handled)
    if libc.prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0:
        raise OSError(ctypes.get_errno(), "prctl(PR_SET_NO_NEW_PRIVS)")
    if libc.syscall(SYS_RESTRICT_SELF, ruleset, 0) != 0:
        raise OSError(ctypes.get_errno(), "landlock_restrict_self")


BASH = ["/usr/bin/bash", "/bin/bash"]


def children():
    """The processes whose parent is this one."""
    me, found = os.getpid(), []
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            with open(f"/proc/{entry}/stat") as stat:
                text = stat.read()
        except OSError:
            continue
        if int(text[text.rindex(")") + 2:].split()[1]) == me:
            found.append(int(entry))
    return found


def end_all():
    """Ends every process the command started. As the subreaper, this process adopts any that lost their parent,
    however they detached, so none is left behind to write after the guard's check."""
    while True:
        left = children()
        if not left:
            return
        for pid in left:
            try:
                os.kill(pid, signal.SIGKILL)
            except OSError:
                pass
        for pid in left:
            try:
                os.waitpid(pid, 0)
            except OSError:
                pass


def run(bash, args, lock):
    """Runs bash as a child, locked by `lock` before it runs anything, adopts what it leaves behind, and ends all of
    it when bash ends. Only the child is locked: from ABI 6 a locked process cannot signal one outside its lock, so
    the command cannot end this process and keep what it started running."""
    libc.prctl(PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0)
    pid = os.fork()
    if pid == 0:
        try:
            lock()
        except OSError as error:
            refuse(f"the lock could not be set up ({os.strerror(error.errno) if error.errno else error})")
            os._exit(126)
        os.execv(bash, [bash, *args])

    def stop(number, _frame):
        try:
            os.kill(pid, number)
        except OSError:
            pass
        end_all()
        os._exit(128 + number)

    for number in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP):
        signal.signal(number, stop)
    while True:
        try:
            _, status = os.waitpid(pid, 0)
            break
        except InterruptedError:
            continue
    end_all()
    code = os.waitstatus_to_exitcode(status)
    return code if code >= 0 else 128 - code


def refuse(why):
    print(f"Glasshouse boundary: {why}, so the command was not run.", file=sys.stderr)
    return 126


def main(argv):
    if argv[1:] == ["--probe"]:
        version = abi()
        print(version)
        return 0 if version >= MIN_ABI else 1
    if argv[1:2] != ["--shell"]:
        return refuse("this launcher was started without --shell")
    version = abi()
    if version == 0:
        return refuse("this system cannot make the protected files read-only (no Landlock)")
    if version < MIN_ABI:
        return refuse(f"this system's Landlock (ABI {version}) cannot keep the protected files whole; it needs ABI {MIN_ABI}, Linux 6.2")
    try:
        policy = json.loads(base64.b64decode(os.environ["GLASSHOUSE_LOCK"]))
        workspace, patterns = policy["workspace"], list(policy["protectedPaths"])
        scratch = policy.get("scratch")
        mode = policy.get("mode", "lock")
    except (KeyError, ValueError, TypeError, AttributeError):
        return refuse("the shell was started without the boundary's policy")
    if mode not in ("outer", "lock"):
        return refuse(f"the boundary's policy names no lock this launcher knows ({mode!r})")
    # Setting up the lock can fail (the workspace gone, no file descriptors left): then nothing runs, with the
    # refusal's status, never a traceback.
    try:
        folders, files = ([workspace], []) if mode == "outer" else plan(workspace, patterns)[:2]
    except OSError as error:
        return refuse(f"the lock could not be set up ({os.strerror(error.errno) if error.errno else error})")
    bash = next((path for path in BASH if os.path.exists(path)), "/bin/sh")
    return run(bash, argv[2:], lambda: restrict(folders, files, version, workspace, scratch))


if __name__ == "__main__":
    sys.exit(main(sys.argv))
