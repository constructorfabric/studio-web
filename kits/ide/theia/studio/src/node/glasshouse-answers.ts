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
// The vendor's documents too: no vendor PRD, design or README leaves either,
// not even a quoted sentence; the agent sums them up in its own words. A
// documentation file is read as prose: a sentence of an answer that carries
// two or more runs of eight words in a row from one of them is withheld, and
// so is a heading or a table row the same as one of theirs. Code blocks in a
// document are code, and are known line by line as code is.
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
import { sessionSecretDigests, sessionSecrets, withoutSessionSecrets } from './session-secrets';

/** Source files whose text counts as code. */
const CODE = /\.(ts|tsx|js|jsx|mjs|cjs|rs|py|go|java|kt|cs|c|h|cpp|hpp|rb|php|swift|scala|vue|svelte|css|scss|sql|sh)$/;
/** Documentation files, read as prose: the vendor's PRDs, designs and READMEs. Data files stay readable. */
const DOC = /\.(md|mdx|markdown|adoc|asciidoc|rst|txt)$/i;
/** Files the index reads: the vendor's code and the vendor's documents. */
const indexed = (name: string): boolean => CODE.test(name) || DOC.test(name);
/**
 * Bytes of documentation read for one session; more is a problem, not a
 * silent cut. Documents run longer than code files, and every word of them is
 * held (STUDIO_ANSWERS_MAX_DOC_BYTES raises it).
 */
const MAX_DOC_BYTES = 16 * 1024 * 1024;
/** Words in a row that a sentence must share with a vendor document to count as copied from it. */
const RUN = 8;
/** Runs of a vendor document in one sentence that withhold it: one shared phrase is a coincidence, two a quote. */
const RUNS_TO_WITHHOLD = 2;
/** A heading or a table row this short is in every document (`Getting started`): only a longer one identifies a quote. */
const MIN_ROW_WORDS = 3;
/**
 * A run, heading or row found in this many of the vendor's documents is the
 * vendor's template ("This decision addresses the following requirements"),
 * not any one document's text: it identifies nothing, and a company document
 * written from the same template would otherwise be withheld. Only documents
 * read at a vendor revision count: copies on disk, which the agent itself can
 * make, never turn a vendor sentence into a template that passes.
 */
const TEMPLATE_DOCS = 3;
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
/**
 * The words of a piece of prose, as the prose matcher compares them: links
 * and tags reduced to their text, markup and punctuation dropped, case folded.
 * The same for the vendor's documents and for an answer, so a quote cannot
 * pass by changing its dress.
 */
const wordsOf = (text: string): string[] => text
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/<[^>]+>/g, ' ')
    .toLowerCase()
    .match(/[\p{L}\p{N}]+/gu) ?? [];
/** A heading (markdown, AsciiDoc) or a table row, compared whole. */
const HEADING = /^\s*(?:#{1,6}|={1,6})\s+\S/;
const TABLE_ROW = /^\s*\|.*\|\s*$/;
/** What a line of prose starts with that is no part of its text: a list marker, a quote marker, a heading's marks. */
const LEAD = /^\s*(?:(?:>\s*)+|[-*+]\s+|\d+[.)]\s+|#{1,6}\s+|={1,6}\s+)/;
const FENCE = /^\s*(```|~~~)/;
/** A table's divider row (`|---|:--:|`): markup only. */
const DIVIDER = /^\s*\|?[\s:|-]+\|?\s*$/;
/**
 * Each word of a piece of prose as two 32-bit FNV-1a hashes, taken once, so
 * the RUN-word runs over it cost a few multiplications each.
 */
const hashWords = (words: readonly string[]): Uint32Array => {
    const out = new Uint32Array(words.length * 2);
    words.forEach((word, at) => {
        let a = 0x811c9dc5;
        let b = 0x9747b28c;
        for (let i = 0; i < word.length; i++) {
            const c = word.charCodeAt(i);
            a = Math.imul(a ^ c, 0x01000193);
            b = Math.imul(b ^ c, 0x5bd1e995);
        }
        out[at * 2] = a;
        out[at * 2 + 1] = b;
    });
    return out;
};
/**
 * The run of RUN words from `from`, as a number: the words' hashes folded in
 * order, 30 bits kept, so the engine holds it as a small integer and a large
 * document's index stays small and quick to build. A sentence needs
 * RUNS_TO_WITHHOLD runs, so a stray collision (about one lookup in a
 * thousand, with a million runs held) withholds nothing on its own.
 */
const runKey = (hashes: Uint32Array, from: number): number => {
    let a = 0x811c9dc5;
    let b = 0x9747b28c;
    for (let at = from * 2; at < (from + RUN) * 2; at += 2) {
        a = Math.imul(a ^ hashes[at], 0x01000193);
        b = Math.imul(b ^ hashes[at + 1], 0x5bd1e995);
        a ^= a >>> 15;
        b ^= b >>> 13;
    }
    return (a ^ Math.imul(b, 0x9e3779b1)) & 0x3fffffff;
};
/** Braces, blank lines and one-word lines are in every file: they cannot identify a quote. */
const significant = (line: string): boolean => line.length >= MIN_INLINE && /[A-Za-z_]{3}/.test(line);
/** A read tool prefixes each line with `<number>: `; a diff with `+`, `-` or a space. */
const bare = (line: string): string => normalize(line.replace(/^\s*L?\d+\s*[:|\t]\s?/, '').replace(/^[+-](?![+-])/, ''));
/**
 * The ways a line of an answer may carry a vendor line: as it is (a read
 * tool's number or a diff's sign taken off), and without a list marker, a
 * quote marker or the backticks around it. A line of YAML starts with `- ` of
 * its own, so both are looked up.
 */
const variants = (line: string): string[] => {
    const plain = bare(line);
    const undressed = bare(line.replace(/^\s*(?:>\s*)+/, '').replace(/^\s*(?:[-*+]|\d+[.)])\s+/, '').replace(/^\s*`+|`+\s*$/g, ''));
    return undressed === plain ? [plain] : [plain, undressed];
};

export const WITHHELD = "[vendor code withheld: ask for a description instead]";
/** What stands for a sentence, a heading or a table row of a vendor document. */
export const WITHHELD_TEXT = "[vendor text withheld: ask for a summary instead]";

export interface AnswerFilterResult {
    readonly text: string;
    /** How many lines or quotes were withheld. */
    readonly withheld: number;
    /** The vendor files (code or documents) they matched, by name only: no line numbers. */
    readonly files: readonly string[];
    readonly secrets: number;
}

/** The vendor's code, line by line, and the vendor's documents, run by run, to recognise any of them in an answer. */
export class VendorAnswerIndex {
    protected readonly lines = new Map<string, number>();
    /** Every run of RUN words of the vendor's documents (runKey), and the document it is in. */
    protected readonly runs = new Map<number, number>();
    /** The vendor documents' headings and table rows of MIN_ROW_WORDS or more, by their words. */
    protected readonly rows = new Map<string, number>();
    /** For a run in more than one vendor document: which documents, up to TEMPLATE_DOCS. */
    protected readonly runSpread = new Map<number, Set<string>>();
    /** For a heading or row in more than one vendor document: which documents, up to TEMPLATE_DOCS. */
    protected readonly rowSpread = new Map<string, Set<string>>();
    protected readonly names: string[] = [];
    /** The files read at a vendor revision, by their place in `names`: the only ones that can make a template. */
    protected readonly atRevision = new Set<number>();

    /**
     * `secrets`: the session's own secrets by value (session-secrets.ts), taken out with the known token formats;
     * `digests`: those the session holds by SHA-256 only (the gate token), taken out by digest.
     */
    constructor(protected readonly secrets: readonly string[] = sessionSecrets(), protected readonly digests: readonly string[] = sessionSecretDigests()) {}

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
            if (match && indexed(match[3])) {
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
            if (!index.roomForText(prefix + blob.name, blob.size)) {
                continue;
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
            index.add(prefix + name, out.subarray(end + 1, end + 1 + length).toString('utf8'), true);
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
        const docBytes = Number.parseInt(env.STUDIO_ANSWERS_MAX_DOC_BYTES ?? '', 10);
        if (Number.isSafeInteger(docBytes) && docBytes > 0) {
            index.maxDocBytes = docBytes;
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
            const files = atRevisions ? [] : git('ls-files', '-z').split('\0').filter(indexed)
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
     * code and documentation files outside any of them. Symbolic links are not followed; inside a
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
                } else if (entry.isFile() && level < 0 && indexed(entry.name)) {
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
    protected maxDocBytes = MAX_DOC_BYTES;
    /** Bytes of documentation read so far, across every source and snapshot. */
    protected docBytes = 0;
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

    /** Every tracked code and documentation file of one repository, as it is on disk. */
    protected addTracked(dir: string, prefix: string): void {
        const names = execFileSync('git', ['ls-files', '-z'], { cwd: dir, maxBuffer: 64 * 1024 * 1024, stdio: ['ignore', 'pipe', 'ignore'] })
            .toString().split('\0').filter(indexed);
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
            } else if (this.room(prefix + name) && this.roomForText(prefix + name, stat.size)) {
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
        this.problem(`the session has more than ${this.maxFiles} files of code and documentation to check (STUDIO_ANSWERS_MAX_FILES)`);
        return false;
    }

    /**
     * Whether a documentation file of `size` bytes fits in what the index may
     * hold of documents; a code file always does (its count is `room`'s). Past
     * the limit the index is incomplete, and says so.
     */
    protected roomForText(name: string, size: number): boolean {
        if (!DOC.test(name)) {
            return true;
        }
        if (this.docBytes + size > this.maxDocBytes) {
            this.problem(`the session has more than ${this.maxDocBytes} bytes of documentation to check (STUDIO_ANSWERS_MAX_DOC_BYTES)`);
            return false;
        }
        this.docBytes += size;
        return true;
    }

    /**
     * Go on recognising what an earlier index of the session knew. A
     * conversation that saw a vendor line before the sources changed can
     * repeat it after, so a rebuild adds to what is withheld, never takes
     * from it.
     */
    keep(earlier: VendorAnswerIndex): void {
        const moved = new Map<number, number>();
        const name = (file: number): number => {
            let at = moved.get(file);
            if (at === undefined) {
                at = this.names.push(earlier.names[file]) - 1;
                moved.set(file, at);
            }
            return at;
        };
        const carry = <K>(from: Map<K, number>, to: Map<K, number>): void => {
            for (const [key, file] of from) {
                if (!to.has(key)) {
                    to.set(key, name(file));
                }
            }
        };
        carry(earlier.lines, this.lines);
        carry(earlier.runs, this.runs);
        carry(earlier.rows, this.rows);
        const carrySpread = <K>(from: Map<K, Set<string>>, to: Map<K, Set<string>>): void => {
            for (const [key, docs] of from) {
                const mine = to.get(key) ?? new Set<string>();
                docs.forEach(doc => mine.size < TEMPLATE_DOCS && mine.add(doc));
                to.set(key, mine);
            }
        };
        carrySpread(earlier.runSpread, this.runSpread);
        carrySpread(earlier.rowSpread, this.rowSpread);
    }

    /**
     * Note that document `file` holds `key` (a run or a row) known as `at`'s:
     * the same name at another snapshot is the same document; a key held by
     * TEMPLATE_DOCS documents, each read at a vendor revision, is the vendor's
     * template.
     */
    protected spreadTo<K>(spread: Map<K, Set<string>>, key: K, at: number, file: number): void {
        if (this.names[at] === this.names[file] || !this.atRevision.has(at) || !this.atRevision.has(file)) {
            return;
        }
        const docs = spread.get(key);
        if (!docs) {
            spread.set(key, new Set([this.names[at], this.names[file]]));
        } else if (docs.size < TEMPLATE_DOCS) {
            docs.add(this.names[file]);
        }
    }

    protected template<K>(spread: Map<K, Set<string>>, key: K): boolean {
        return (spread.get(key)?.size ?? 1) >= TEMPLATE_DOCS;
    }

    get size(): number {
        return this.names.length;
    }

    /**
     * One vendor file: a documentation file (by its name) is read as prose,
     * any other as code. `atRevision`: read from a vendor revision, not from
     * disk, so it may count towards a template (TEMPLATE_DOCS).
     */
    add(name: string, content: string, atRevision = false): void {
        const file = this.names.push(name) - 1;
        if (atRevision) {
            this.atRevision.add(file);
        }
        if (DOC.test(name)) {
            this.addDocument(file, content);
            return;
        }
        this.addLines(file, content.split('\n'));
    }

    protected addLines(file: number, lines: readonly string[]): void {
        for (const line of lines.map(normalize)) {
            if (significant(line) && !this.lines.has(line)) {
                this.lines.set(line, file);
            }
        }
    }

    /**
     * A vendor document: its code blocks line by line, as code; its headings
     * and table rows whole; every run of RUN words of each paragraph, list
     * item, heading and row. Wrapped lines are joined first, so a run is
     * known however the document or the answer wraps it.
     */
    protected addDocument(file: number, content: string): void {
        const lines = content.split(/\r?\n/);
        let paragraph: string[] = [];
        const flush = (): void => {
            if (paragraph.length) {
                this.addRuns(file, wordsOf(paragraph.join(' ')));
                paragraph = [];
            }
        };
        for (let at = 0; at < lines.length; at++) {
            const line = lines[at];
            const fence = FENCE.exec(line);
            if (fence) {
                flush();
                let end = at + 1;
                while (end < lines.length && !lines[end].trim().startsWith(fence[1])) {
                    end++;
                }
                this.addLines(file, lines.slice(at + 1, end));
                at = end;
                continue;
            }
            if (!line.trim() || DIVIDER.test(line) && line.includes('-')) {
                flush();
                continue;
            }
            if (HEADING.test(line) || TABLE_ROW.test(line)) {
                flush();
                const words = wordsOf(line);
                if (words.length >= MIN_ROW_WORDS) {
                    const row = words.join(' ');
                    const at = this.rows.get(row);
                    if (at === undefined) {
                        this.rows.set(row, file);
                    } else {
                        this.spreadTo(this.rowSpread, row, at, file);
                    }
                }
                this.addRuns(file, words);
                continue;
            }
            if (LEAD.test(line) && !/^\s*>/.test(line)) {
                // A list item starts a paragraph of its own.
                flush();
            }
            paragraph.push(line.replace(LEAD, ''));
        }
        flush();
    }

    protected addRuns(file: number, words: readonly string[]): void {
        const hashes = hashWords(words);
        for (let from = 0; from + RUN <= words.length; from++) {
            const key = runKey(hashes, from);
            const at = this.runs.get(key);
            if (at === undefined) {
                this.runs.set(key, file);
            } else if (at !== file) {
                this.spreadTo(this.runSpread, key, at, file);
            }
        }
    }

    /** The vendor file a line of an answer comes from, if it is one of the vendor's lines. */
    protected source(line: string): string | undefined {
        for (const candidate of variants(line)) {
            if (!significant(candidate)) {
                continue;
            }
            const file = this.lines.get(candidate) ?? this.lines.get(candidate.replace(/[;,]$/, ''));
            if (file !== undefined) {
                return this.names[file];
            }
        }
        return undefined;
    }

    /**
     * The vendor document a piece of prose (a sentence, a heading, a table
     * row) is copied from: it equals a vendor heading or row, or it carries
     * RUNS_TO_WITHHOLD runs of one.
     */
    protected copiedFrom(text: string, whole: boolean): string | undefined {
        const words = wordsOf(text);
        if (whole && words.length >= MIN_ROW_WORDS) {
            const row = words.join(' ');
            const file = this.rows.get(row);
            if (file !== undefined && !this.template(this.rowSpread, row)) {
                return this.names[file];
            }
        }
        let found = 0;
        const hashes = hashWords(words);
        for (let from = 0; from + RUN <= words.length; from++) {
            const key = runKey(hashes, from);
            const file = this.runs.get(key);
            if (file !== undefined && !this.template(this.runSpread, key) && ++found >= RUNS_TO_WITHHOLD) {
                return this.names[file];
            }
        }
        return undefined;
    }

    /**
     * A paragraph of an answer, its lines joined: each sentence copied from a
     * vendor document withheld, the rest kept. Untouched, its lines come back
     * as they were.
     */
    protected prose(lines: readonly string[], note: (file: string, marker: string) => string): string[] {
        if (!this.runs.size && !this.rows.size) {
            return [...lines];
        }
        const lead = LEAD.exec(lines[0])?.[0] ?? '';
        const first = lines[0].slice(lead.length);
        if (lines.length === 1 && (HEADING.test(lines[0]) || TABLE_ROW.test(lines[0]))) {
            const file = this.copiedFrom(lines[0], true);
            return [file ? `${TABLE_ROW.test(lines[0]) ? '' : lead}${note(file, WITHHELD_TEXT)}` : lines[0]];
        }
        const joined = [first, ...lines.slice(1).map(line => line.trim())].join(' ');
        const sentences = joined.split(/(?<=[.!?])\s+(?=\S)/);
        let hit = false;
        const out = sentences.map(sentence => {
            const file = this.copiedFrom(sentence, false);
            if (!file) {
                return sentence;
            }
            hit = true;
            return note(file, WITHHELD_TEXT);
        });
        return hit ? [lead + out.join(' ')] : [...lines];
    }

    /**
     * What the outside client may read of `input`: secrets removed; every
     * code block that holds a vendor line withheld whole; every other vendor
     * line, and every inline quote of one, withheld; every sentence, heading
     * and table row copied from a vendor document withheld.
     */
    filter(input: string): AnswerFilterResult {
        const literal = withoutSessionSecrets(input, this.secrets, '[secret removed]', this.digests);
        let secrets = literal.count;
        const text = SECRETS.reduce((current, pattern) => current.replace(pattern, () => {
            secrets++;
            return '[secret removed]';
        }), literal.text);
        const files = new Set<string>();
        let withheld = 0;
        const note = (file: string, marker = WITHHELD): string => {
            files.add(file);
            withheld++;
            return marker;
        };
        const lines = text.split('\n');
        const out: string[] = [];
        // The lines of prose since the last break (a blank line, a code block, a heading, a list item).
        let paragraph: string[] = [];
        const flush = (): void => {
            if (paragraph.length) {
                out.push(...this.prose(paragraph, note));
                paragraph = [];
            }
        };
        for (let at = 0; at < lines.length; at++) {
            const fence = FENCE.exec(lines[at]);
            if (fence) {
                flush();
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
            if (!lines[at].trim()) {
                flush();
                out.push(lines[at]);
                continue;
            }
            const whole = this.source(lines[at]);
            if (whole) {
                flush();
                out.push(note(whole));
                continue;
            }
            const line = lines[at].replace(/`([^`\n]+)`/g, (quote, inner: string) => {
                const file = this.source(inner);
                return file ? `\`${note(file)}\`` : quote;
            });
            if (HEADING.test(line) || TABLE_ROW.test(line)) {
                flush();
                out.push(...this.prose([line], note));
                continue;
            }
            if (LEAD.test(line) && !/^\s*>/.test(line)) {
                flush();
            }
            paragraph.push(line);
        }
        flush();
        return { text: withheld ? out.join('\n') : text, withheld, files: [...files], secrets };
    }
}
