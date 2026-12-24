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

import { execFileSync } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';

/** Source files whose text counts as code. Documentation and data stay readable. */
const CODE = /\.(ts|tsx|js|jsx|mjs|cjs|rs|py|go|java|kt|cs|c|h|cpp|hpp|rb|php|swift|scala|vue|svelte|css|scss|sql|sh)$/;
const MAX_FILE = 512 * 1024;
const MAX_FILES = 8000;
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

    protected addRevision(root: string, revision: string): void {
        const index = this;
        if (!/^[A-Za-z0-9._/-]+$/.test(revision) || revision.startsWith('-')) {
            throw new Error(`not a git revision: ${revision}`);
        }
        const listing = execFileSync('git', ['ls-tree', '-r', '-z', '-l', revision], { cwd: root, maxBuffer: 64 * 1024 * 1024 })
            .toString().split('\0').filter(Boolean);
        const blobs: Array<{ name: string; sha: string }> = [];
        for (const entry of listing) {
            const match = /^\d+ blob ([0-9a-f]+)\s+(\d+)\t(.+)$/.exec(entry);
            if (match && CODE.test(match[3]) && Number(match[2]) <= MAX_FILE) {
                blobs.push({ sha: match[1], name: match[3] });
            }
        }
        for (const { name, sha } of blobs.slice(0, MAX_FILES)) {
            index.add(name, execFileSync('git', ['cat-file', 'blob', sha], { cwd: root, maxBuffer: MAX_FILE * 2 }).toString('utf8'));
        }
    }

    /** Every tracked code file of the workspace: the fail-closed reading, when the import revision is unknown. */
    static fromWorkspace(root: string): VendorAnswerIndex {
        const index = new VendorAnswerIndex();
        let names: string[] = [];
        try {
            names = execFileSync('git', ['ls-files', '-z'], { cwd: root, maxBuffer: 64 * 1024 * 1024 }).toString().split('\0');
        } catch {
            // Not a repository: nothing is known as vendor code.
        }
        for (const name of names.filter(candidate => CODE.test(candidate)).slice(0, MAX_FILES)) {
            try {
                const file = path.join(root, name);
                if (fs.statSync(file).size <= MAX_FILE) {
                    index.add(name, fs.readFileSync(file, 'utf8'));
                }
            } catch {
                // Deleted since the listing.
            }
        }
        return index;
    }

    /**
     * The index for a session: the vendor's import revisions when the launch
     * names them (STUDIO_VENDOR_REVISION, comma-separated, from the vendor-code
     * kit's record of what it copied: #1320), otherwise every tracked code
     * file. A revision the clone does not hold, or one that is not a revision,
     * falls back to every tracked code file too: the filter fails closed.
     */
    static forSession(root: string, env: NodeJS.ProcessEnv = process.env): VendorAnswerIndex {
        const revisions = (env.STUDIO_VENDOR_REVISION ?? '').split(',').map(r => r.trim()).filter(Boolean);
        if (revisions.length === 0) {
            return VendorAnswerIndex.fromWorkspace(root);
        }
        try {
            return VendorAnswerIndex.fromGitRevision(root, revisions);
        } catch {
            return VendorAnswerIndex.fromWorkspace(root);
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
