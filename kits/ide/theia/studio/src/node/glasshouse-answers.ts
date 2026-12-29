// The answer an outside client gets from the session's agent in Glasshouse
// (ADR-0094 D6 as amended on 2026-12-23).
//
// No vendor code leaves the boundary: not a long quotation, not three lines,
// not one. A determined client could rebuild a file from many short quotes, so
// there is no allowance to count against. The agent answers in its own words;
// any line of the vendor's code in what it wrote is withheld, and so is every
// code block holding one. The company's own code, written on top of the
// vendor's, is not the vendor's and passes.
//
// Which code is the vendor's: the files as they stood at the vendor's import
// (a git revision, `fromGitRevision`). Without one, every tracked code file
// counts as the vendor's: the filter fails closed, and the company's code is
// withheld with it until the session knows the revision.
//
// Where: every source of the session (#1333). A session's workspace root is
// usually a plain directory and its sources are repositories under it
// (`/workspace/<name>`, cloned behind the running IDE), so the index reads
// each repository it finds there, and code files outside any repository too.
// When it cannot read all of it (a repository mid-clone, more code than it
// can hold), it says so (`problems`), and the session gives no answer rather
// than an unchecked one.

import { execFileSync } from 'child_process';
import { createHash } from 'crypto';
import * as fs from 'fs';
import * as path from 'path';

/** Source files whose text counts as code. Documentation and data stay readable. */
const CODE = /\.(ts|tsx|js|jsx|mjs|cjs|rs|py|go|java|kt|cs|c|h|cpp|hpp|rb|php|swift|scala|vue|svelte|css|scss|sql|sh)$/;
/**
 * A code file larger than this is not read; one there makes the index
 * incomplete, not quietly smaller. Generated bundles run to a few MiB.
 */
const MAX_FILE = 4 * 1024 * 1024;
/**
 * Code files read for one session, across all its sources; more is a problem,
 * not a silent cut. A larger codebase raises it (STUDIO_ANSWERS_MAX_FILES), at
 * the cost of the session's memory.
 */
const MAX_FILES = 8000;
/** Directories walked to find the session's sources (as the repository discovery does). */
const MAX_DIRECTORIES = 50_000;
/** Never walked: git's own data, and installed dependencies (not the vendor's code as shipped in a source). */
const SKIPPED_DIRECTORIES = new Set(['.git', 'node_modules']);
/**
 * How deep a repository is looked into for repositories of its own (a CLI
 * workspace's `.workspace-sources/<name>`): its tracked files are read through
 * git, so the walk need not go through its build output (`target/`, `dist/`).
 */
const NESTED_DEPTH = 3;
const REVISION = /^[0-9a-f]{7,64}$/i;
/** An inline quote this short says nothing about where it came from (`self`, `Ok(())`). */
const MIN_INLINE = 12;

const SECRETS = [
    /\bsk-[A-Za-z0-9_-]{20,}\b/g,
    /\bgh[pousr]_[A-Za-z0-9]{36,}\b/g,
    /\bAKIA[0-9A-Z]{16}\b/g,
    /\bxox[baprs]-[A-Za-z0-9-]{10,}\b/g,
    /-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----/g,
];

const normalize = (line: string): string => line.trim().replace(/\s+/g, ' ');
/** Braces, blank lines and one-word lines are in every file: they cannot identify a quote. */
const significant = (line: string): boolean => line.length >= MIN_INLINE && /[A-Za-z_]{3}/.test(line);
/** A read tool prefixes each line with `<number>: `; a diff with `+`, `-` or a space. */
const bare = (line: string): string => normalize(line.replace(/^\s*\d+\s*[:|\t]\s?/, '').replace(/^[+-](?![+-])/, ''));

export const WITHHELD = "[vendor code withheld: ask for a description instead]";

export interface AnswerFilterResult {
    readonly text: string;
    /** How many lines or quotes were withheld. */
    readonly withheld: number;
    /** The vendor files they matched, by name only: no line numbers. */
    readonly files: readonly string[];
    readonly secrets: number;
}

/** The vendor's code, line by line, to recognise any of it in an answer. */
export class VendorAnswerIndex {
    protected readonly lines = new Map<string, number>();
    protected readonly names: string[] = [];

    /**
     * The vendor's files as of `revision` (the import of the vendor's code), or
     * of each of several: every snapshot of the vendor's code a share copied
     * into the repository, so a line the vendor had in any of them is the
     * vendor's.
     */
    static fromGitRevision(root: string, revision: string | readonly string[]): VendorAnswerIndex {
        const index = new VendorAnswerIndex();
        for (const one of typeof revision === 'string' ? [revision] : revision) {
            index.addRevision(root, one);
        }
        return index;
    }

    protected addRevision(root: string, revision: string, prefix = ''): void {
        const index = this;
        if (!/^[A-Za-z0-9._/-]+$/.test(revision) || revision.startsWith('-')) {
            throw new Error(`not a git revision: ${revision}`);
        }
        const listing = execFileSync('git', ['ls-tree', '-r', '-z', '-l', revision], { cwd: root, maxBuffer: 64 * 1024 * 1024 })
            .toString().split('\0').filter(Boolean);
        const blobs: Array<{ name: string; sha: string; size: number }> = [];
        for (const entry of listing) {
            const match = /^\d+ blob ([0-9a-f]+)\s+(\d+)\t(.+)$/.exec(entry);
            if (match && CODE.test(match[3])) {
                if (Number(match[2]) > MAX_FILE) {
                    index.problem(`${prefix}${match[3]} is larger than ${MAX_FILE / 1024 / 1024} MiB`);
                } else {
                    blobs.push({ sha: match[1], name: match[3], size: Number(match[2]) });
                }
            }
        }
        const taken: typeof blobs = [];
        for (const blob of blobs) {
            if (!index.room(prefix + blob.name)) {
                break;
            }
            taken.push(blob);
        }
        if (!taken.length) {
            return;
        }
        // One `git cat-file --batch` for all of them, not one process a file: the IDE's backend waits on it.
        const size = taken.reduce((sum, blob) => sum + blob.size, 0);
        const out = execFileSync('git', ['cat-file', '--batch'], {
            cwd: root, input: taken.map(blob => blob.sha).join('\n') + '\n', maxBuffer: size + taken.length * 128 + 1024,
        });
        let at = 0;
        for (const { name, sha } of taken) {
            const end = out.indexOf(0x0a, at);
            const header = /^([0-9a-f]+) blob (\d+)$/.exec(out.subarray(at, end < 0 ? out.length : end).toString('latin1'));
            if (end < 0 || !header || header[1] !== sha) {
                throw new Error(`git did not give ${prefix}${name} at ${revision}`);
            }
            const length = Number(header[2]);
            index.add(prefix + name, out.subarray(end + 1, end + 1 + length).toString('utf8'));
            at = end + 1 + length + 1;
        }
    }

    /** Every code file of the session's sources, none taken at a revision: the fail-closed reading, when the import revision is unknown. */
    static fromWorkspace(root: string): VendorAnswerIndex {
        return VendorAnswerIndex.forSession(root, {});
    }

    /**
     * The index for a session (#1333): every repository under `root` (the
     * root itself when it is one), and the code files outside any repository.
     * The launch names the vendor's import revisions (STUDIO_VENDOR_REVISION,
     * comma-separated, from the vendor-code kit's record of what it copied:
     * #1320); a repository is read at them when it holds them all; one that
     * holds only some (which of the others is its own cannot be told) or none
     * also counts every tracked code file as the vendor's (fail closed). Code
     * outside any repository has no history to tell, so it counts as the
     * vendor's too. What could not be read is in `problems`.
     */
    static forSession(root: string, env: NodeJS.ProcessEnv = process.env): VendorAnswerIndex {
        const index = new VendorAnswerIndex();
        index.workspace = root;
        const limit = Number.parseInt(env.STUDIO_ANSWERS_MAX_FILES ?? '', 10);
        if (Number.isSafeInteger(limit) && limit > 0) {
            index.maxFiles = limit;
        }
        const revisions = VendorAnswerIndex.revisionsOf(env);
        const found = VendorAnswerIndex.findSources(root);
        if (found.truncated) {
            index.problem(`the workspace has more than ${VendorAnswerIndex.maxDirectories} directories to look through`);
        }
        for (const dir of found.unreadable) {
            index.problem(`the directory ${dir} could not be read`);
        }
        for (const repository of found.repositories) {
            index.addRepository(root, repository, revisions);
        }
        for (const file of found.loose) {
            index.addFile(root, file);
        }
        return index;
    }

    /**
     * What the index of `root` depends on: for each repository, whether a
     * checkout is under way, which of the launch's vendor revisions it holds,
     * and, unless it holds them all (read at them only), its checked-out
     * commit and each tracked code file; one read at them only gives just
     * whether it has a commit, so its own commits do not rebuild the index; each code file outside any
     * repository; and whether the walk stopped early. Files are stamped by size, modification and change time, so an
     * edit counts even when git is told to ignore it. A source cloned after
     * the index was built, a fetch, a pull or an edit changes it.
     */
    static fingerprint(root: string, env: NodeJS.ProcessEnv = process.env): string {
        const found = VendorAnswerIndex.findSources(root);
        const revisions = VendorAnswerIndex.revisionsOf(env);
        const parts: string[] = [];
        const stamp = (file: string): string => {
            try {
                const stat = fs.lstatSync(file);
                return `${stat.size}:${stat.mtimeMs}:${stat.ctimeMs}`;
            } catch {
                return 'gone';
            }
        };
        for (const repository of found.repositories) {
            const dir = path.join(root, repository);
            const git = (...args: string[]): string => {
                try {
                    return execFileSync('git', args, { cwd: dir, maxBuffer: 64 * 1024 * 1024, stdio: ['ignore', 'pipe', 'ignore'] }).toString();
                } catch {
                    return '?';
                }
            };
            const held = [...new Set(revisions)].filter(revision => VendorAnswerIndex.holds(dir, revision));
            // Read at every revision the launch names, a repository's files on
            // disk and its own commits are not looked at (addRepository): an
            // edit or a commit there cannot change the index.
            const atRevisions = held.length > 0 && held.length === new Set(revisions).size;
            const head = git('rev-parse', '-q', '--verify', 'HEAD').trim();
            const files = atRevisions ? [] : git('ls-files', '-z').split('\0').filter(name => CODE.test(name))
                .map(name => `${name}=${stamp(path.join(dir, name))}`);
            parts.push(`${repository}@${atRevisions ? (head && head !== '?' ? 'commit' : 'none') : head} ${VendorAnswerIndex.checkingOut(dir) ? 'lock' : ''} [${held.join(',')}] ${files.join(',')}`);
        }
        for (const file of found.loose) {
            parts.push(`${file}=${stamp(path.join(root, file))}`);
        }
        parts.push(...found.unreadable.map(dir => `unreadable:${dir}`));
        if (found.truncated) {
            parts.push('truncated');
        }
        return createHash('sha256').update(parts.join('\n')).digest('hex');
    }

    /** The vendor's import revisions the launch names (STUDIO_VENDOR_REVISION, comma-separated). */
    protected static revisionsOf(env: NodeJS.ProcessEnv): string[] {
        return (env.STUDIO_VENDOR_REVISION ?? '').split(',').map(r => r.trim()).filter(r => REVISION.test(r));
    }

    /** Whether the repository at `dir` holds the commit `revision`. */
    protected static holds(dir: string, revision: string): boolean {
        try {
            execFileSync('git', ['cat-file', '-e', `${revision}^{commit}`], { cwd: dir, stdio: 'ignore' });
            return true;
        } catch {
            return false;
        }
    }

    /** Whether git is writing the repository's index (a clone's first checkout, a pull). */
    protected static checkingOut(dir: string): boolean {
        try {
            const gitDir = execFileSync('git', ['rev-parse', '--absolute-git-dir'], { cwd: dir, stdio: ['ignore', 'pipe', 'ignore'] }).toString().trim();
            return fs.existsSync(path.join(gitDir, 'index.lock'));
        } catch {
            return false;
        }
    }

    /**
     * The repositories under `root` (relative paths, `.` for the root) and the
     * code files outside any of them. Symbolic links are not followed; inside a
     * repository only NESTED_DEPTH levels are looked through.
     */
    static findSources(root: string): { repositories: string[]; loose: string[]; unreadable: string[]; truncated: boolean } {
        const repositories: string[] = [];
        const loose: string[] = [];
        const unreadable: string[] = [];
        // `depth`: levels below the nearest repository; -1 outside any.
        const queue: Array<{ dir: string; depth: number }> = [{ dir: '.', depth: -1 }];
        // Where every directory walked must really be: a folder above one in
        // the queue swapped for a link out would otherwise take the walk with it.
        const within = (dir: string): boolean => dir === '.' || VendorAnswerIndex.inside(root, path.join(root, dir));
        let walked = 0;
        while (queue.length) {
            const { dir, depth } = queue.shift()!;
            if (++walked > VendorAnswerIndex.maxDirectories) {
                return { repositories, loose, unreadable, truncated: true };
            }
            let entries: fs.Dirent[];
            try {
                // Listed as a directory, it may have been swapped for a link
                // since: one is never followed. This narrows the window; the
                // read itself checks where a file really is (addFile).
                if (dir !== '.' && !fs.lstatSync(path.join(root, dir)).isDirectory()) {
                    continue;
                }
                if (!within(dir)) {
                    unreadable.push(dir);
                    continue;
                }
                entries = fs.readdirSync(path.join(root, dir), { withFileTypes: true });
                // Checked again once listed, so a swap during the listing counts too.
                if (!within(dir)) {
                    unreadable.push(dir);
                    continue;
                }
            } catch (error) {
                if ((error as NodeJS.ErrnoException).code !== 'ENOENT') {
                    unreadable.push(dir);
                }
                continue;
            }
            const isRepository = entries.some(entry => entry.name === '.git' && (entry.isDirectory() || entry.isFile()));
            if (isRepository) {
                repositories.push(dir);
            }
            const level = isRepository ? 0 : depth;
            for (const entry of entries) {
                const name = dir === '.' ? entry.name : path.join(dir, entry.name);
                if (entry.isDirectory() && !SKIPPED_DIRECTORIES.has(entry.name) && level < NESTED_DEPTH) {
                    queue.push({ dir: name, depth: level < 0 ? -1 : level + 1 });
                } else if (entry.isFile() && level < 0 && CODE.test(entry.name)) {
                    loose.push(name);
                }
            }
        }
        return { repositories, loose, unreadable, truncated: false };
    }

    /** Directories walked before the walk stops (and the index is incomplete). */
    protected static maxDirectories = MAX_DIRECTORIES;
    protected readonly problemList: string[] = [];
    protected maxFiles = MAX_FILES;
    /** The files counted against the limit: each name once, however many snapshots hold it. */
    protected readonly counted = new Set<string>();
    /** The session's workspace (forSession): no file outside it is read, whatever the walk found. */
    protected workspace = '';

    /** Why the index is not the whole of the session's code; empty when it is. */
    get problems(): readonly string[] {
        return this.problemList;
    }

    protected problem(why: string): void {
        if (!this.problemList.includes(why)) {
            this.problemList.push(why);
        }
    }

    /** One repository of the session: at the vendor revisions it holds, else every tracked code file. */
    protected addRepository(root: string, repository: string, revisions: readonly string[]): void {
        const dir = path.join(root, repository);
        const prefix = repository === '.' ? '' : `${repository}/`;
        const held = [...new Set(revisions)].filter(revision => VendorAnswerIndex.holds(dir, revision));
        try {
            // A repository is never its own boundary: it must be in the workspace.
            if (repository !== '.' && !VendorAnswerIndex.inside(root, dir)) {
                throw new Error('not in the workspace');
            }
            // A clone still under way has a `.git` git does not take yet; it
            // would answer for the repository around it, if any, and list nothing.
            const top = execFileSync('git', ['rev-parse', '--show-toplevel'], { cwd: dir, stdio: ['ignore', 'pipe', 'ignore'] }).toString().trim();
            if (fs.realpathSync(top) !== fs.realpathSync(dir)) {
                throw new Error('not a repository of its own yet');
            }
            // Its first checkout writes the index under a lock, and until then
            // `ls-files` lists nothing, successfully; a repository with no
            // commit has nothing tracked to read either.
            execFileSync('git', ['rev-parse', '-q', '--verify', 'HEAD^{commit}'], { cwd: dir, stdio: 'ignore' });
            if (VendorAnswerIndex.checkingOut(dir)) {
                throw new Error('a checkout is under way');
            }
            // The launch names the imports of every source, not which source
            // holds which. One this repository lacks may be another source's,
            // or history its clone left out (a single branch, a shallow
            // clone), whose lines are on disk with nothing to know them by.
            // Which it is cannot be told, so a repository holding only some of
            // them is read at those and, as one holding none, every tracked
            // code file on disk counts as the vendor's: its own code is
            // withheld too, but nothing of the vendor's passes.
            for (const revision of held) {
                this.addRevision(dir, revision, prefix);
            }
            if (!held.length || held.length < new Set(revisions).size) {
                this.addTracked(dir, prefix);
            }
        } catch {
            this.problem(`the source ${repository === '.' ? 'at the workspace root' : repository} could not be read (still being cloned or checked out, or not in the workspace?)`);
        }
    }

    /** Every tracked code file of one repository, as it is on disk. */
    protected addTracked(dir: string, prefix: string): void {
        const names = execFileSync('git', ['ls-files', '-z'], { cwd: dir, maxBuffer: 64 * 1024 * 1024, stdio: ['ignore', 'pipe', 'ignore'] })
            .toString().split('\0').filter(name => CODE.test(name));
        for (const name of names) {
            this.addFile(dir, name, prefix);
        }
    }

    /** A code file on disk; `prefix` names its source in the index. */
    protected addFile(dir: string, name: string, prefix = ''): void {
        try {
            const file = path.join(dir, name);
            const stat = fs.lstatSync(file);
            if (!stat.isFile()) {
                return;
            }
            if (!this.within(dir, file)) {
                // A file a moment ago, now somewhere else: a gap, not read.
                this.problem(`${prefix}${name} could not be read`);
                return;
            }
            if (stat.size > MAX_FILE) {
                this.problem(`${prefix}${name} is larger than ${MAX_FILE / 1024 / 1024} MiB`);
            } else if (this.room(prefix + name)) {
                this.add(prefix + name, this.read(dir, file, stat, `${prefix}${name}`));
            }
        } catch (error) {
            // Deleted since the listing is not a gap; anything else is.
            const code = (error as NodeJS.ErrnoException).code;
            if (code === 'ETOOBIG') {
                this.problem(`${prefix}${name} is larger than ${MAX_FILE / 1024 / 1024} MiB`);
            } else if (code !== 'ENOENT') {
                this.problem(`${prefix}${name} could not be read`);
            }
        }
    }

    /**
     * The text of `file`, read through the one descriptor that was checked:
     * opened without following a link, the same file `lstat` saw, and really
     * in the workspace where it was opened. A file swapped since the check, or
     * replaced once open (an editor's save), is a gap in the index, not read;
     * so is one grown past MAX_FILE.
     */
    protected read(dir: string, file: string, seen: fs.Stats, name: string): string {
        const fd = fs.openSync(file, fs.constants.O_RDONLY | (fs.constants.O_NOFOLLOW ?? 0));
        try {
            const changed = () => Object.assign(new Error(`${name} changed while it was read`), { code: 'ECHANGED' });
            const tooBig = () => Object.assign(new Error(`${name} is larger than the limit`), { code: 'ETOOBIG' });
            const opened = fs.fstatSync(fd);
            if (!opened.isFile() || opened.dev !== seen.dev || opened.ino !== seen.ino) {
                throw changed();
            }
            let inside = false;
            try {
                // Where the open really landed (Linux), whatever its path went through. A file
                // replaced since it was opened reads as `<path> (deleted)`: not where it was.
                let where: string;
                try {
                    where = fs.readlinkSync(`/proc/self/fd/${fd}`);
                } catch {
                    where = fs.realpathSync(file);
                }
                inside = this.within(dir, where);
            } catch {
                inside = false;
            }
            if (!inside) {
                throw changed();
            }
            if (opened.size > MAX_FILE) {
                throw tooBig();
            }
            const bytes = fs.readFileSync(fd);
            // Grown since the size was taken.
            if (bytes.length > MAX_FILE) {
                throw tooBig();
            }
            return bytes.toString('utf8');
        } finally {
            fs.closeSync(fd);
        }
    }

    /** Whether `file` is under `dir` and in the session's workspace, through no link. */
    protected within(dir: string, file: string): boolean {
        return VendorAnswerIndex.inside(dir, file) && (!this.workspace || VendorAnswerIndex.inside(this.workspace, file));
    }

    /** Whether `file` really is under `dir`, through no link: a folder swapped for one after the listing is not read through. */
    protected static inside(dir: string, file: string): boolean {
        return fs.realpathSync(file).startsWith(fs.realpathSync(dir) + path.sep);
    }

    /**
     * Whether the file `name` fits: one already counted (the same file at
     * another vendor snapshot) always does; past the limit the index is
     * incomplete, and says so.
     */
    protected room(name: string): boolean {
        if (this.counted.has(name) || this.counted.size < this.maxFiles) {
            this.counted.add(name);
            return true;
        }
        this.problem(`the session has more than ${this.maxFiles} code files to check (STUDIO_ANSWERS_MAX_FILES)`);
        return false;
    }

    /**
     * Go on recognising what an earlier index of the session knew. A
     * conversation that saw a vendor line before the sources changed can
     * repeat it after, so a rebuild adds to what is withheld, never takes
     * from it.
     */
    keep(earlier: VendorAnswerIndex): void {
        const moved = new Map<number, number>();
        for (const [line, file] of earlier.lines) {
            if (this.lines.has(line)) {
                continue;
            }
            let at = moved.get(file);
            if (at === undefined) {
                at = this.names.push(earlier.names[file]) - 1;
                moved.set(file, at);
            }
            this.lines.set(line, at);
        }
    }

    get size(): number {
        return this.names.length;
    }

    add(name: string, content: string): void {
        const file = this.names.push(name) - 1;
        for (const line of content.split('\n').map(normalize)) {
            if (significant(line) && !this.lines.has(line)) {
                this.lines.set(line, file);
            }
        }
    }

    /** The vendor file a line of an answer comes from, if it is one of the vendor's lines. */
    protected source(line: string): string | undefined {
        const candidate = bare(line);
        if (!significant(candidate)) {
            return undefined;
        }
        const file = this.lines.get(candidate) ?? this.lines.get(candidate.replace(/[;,]$/, ''));
        return file === undefined ? undefined : this.names[file];
    }

    /**
     * What the outside client may read of `input`: secrets removed; every
     * code block that holds a vendor line withheld whole; every other vendor
     * line, and every inline quote of one, withheld.
     */
    filter(input: string): AnswerFilterResult {
        let secrets = 0;
        const text = SECRETS.reduce((current, pattern) => current.replace(pattern, () => {
            secrets++;
            return '[secret removed]';
        }), input);
        const files = new Set<string>();
        let withheld = 0;
        const note = (file: string): string => {
            files.add(file);
            withheld++;
            return WITHHELD;
        };
        const lines = text.split('\n');
        const out: string[] = [];
        for (let at = 0; at < lines.length; at++) {
            const fence = /^\s*(```|~~~)/.exec(lines[at]);
            if (fence) {
                let end = at + 1;
                while (end < lines.length && !lines[end].trim().startsWith(fence[1])) {
                    end++;
                }
                const body = lines.slice(at + 1, end);
                const hit = body.map(line => this.source(line)).find((file): file is string => file !== undefined);
                if (hit) {
                    out.push(note(hit));
                } else {
                    out.push(...lines.slice(at, Math.min(end + 1, lines.length)));
                }
                at = end;
                continue;
            }
            const whole = this.source(lines[at]);
            if (whole) {
                out.push(note(whole));
                continue;
            }
            out.push(lines[at].replace(/`([^`\n]+)`/g, (quote, inner: string) => {
                const file = this.source(inner);
                return file ? `\`${note(file)}\`` : quote;
            }));
        }
        return { text: withheld ? out.join('\n') : text, withheld, files: [...files], secrets };
    }
}
