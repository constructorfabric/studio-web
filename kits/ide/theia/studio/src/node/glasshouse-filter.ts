import { execFileSync } from 'child_process';
import * as fs from 'fs';
import * as path from 'path';
import { sessionSecretDigests, sessionSecrets, withoutSessionSecrets } from './session-secrets';

/** Source files whose text counts as the vendor's code. Documentation and data stay readable. */
const CODE = /\.(ts|tsx|js|jsx|mjs|cjs|rs|py|go|java|kt|cs|c|h|cpp|hpp|rb|php|swift|scala|vue|svelte|css|scss|sql|sh)$/;
const MAX_FILE = 512 * 1024;
const MAX_FILES = 8000;
/** A run counts as copied code from this many matching lines that carry real content. */
const MIN_SIGNIFICANT = 3;

const SECRETS = [
    /\bsk-[A-Za-z0-9_-]{20,}\b/g,
    /\bgh[pousr]_[A-Za-z0-9]{36,}\b/g,
    /\bAKIA[0-9A-Z]{16}\b/g,
    /\bxox[baprs]-[A-Za-z0-9-]{10,}\b/g,
    /-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----/g,
];

const normalize = (line: string): string => line.trim().replace(/\s+/g, ' ');
/** Braces, blank lines and one-word lines appear everywhere; they extend a match but cannot start one. */
const significant = (line: string): boolean => line.length >= 12 && /[A-Za-z_]{3}/.test(line);
/** The agent's read tool prefixes each line with `<number>: `. */
const unnumbered = (line: string): string => line.replace(/^\s*\d+\s*[:|\t]\s?/, '');

export interface FilterResult {
    text: string;
    /** Replaced spans, as `file#Lfrom-to`. */
    spans: string[];
    secrets: number;
}

/** Every code file of the workspace, line by line, to recognise its text when it is about to leave. */
export class VendorCodeIndex {
    protected readonly files: Array<{ name: string; lines: string[] }> = [];
    protected readonly where = new Map<string, Array<[file: number, line: number]>>();

    /**
     * `secrets`: the session's own secrets by value (session-secrets.ts), taken out with the known token formats;
     * `digests`: those the session holds by SHA-256 only (the gate token), taken out by digest.
     */
    constructor(protected readonly secrets: readonly string[] = sessionSecrets(), protected readonly digests: readonly string[] = sessionSecretDigests()) {}

    static fromWorkspace(root: string): VendorCodeIndex {
        const index = new VendorCodeIndex();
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

    get size(): number {
        return this.files.length;
    }

    add(name: string, content: string): void {
        const lines = content.split('\n').map(normalize);
        const file = this.files.push({ name, lines }) - 1;
        lines.forEach((line, at) => {
            if (significant(line)) {
                const known = this.where.get(line);
                if (known) {
                    // A line found in very many places says little about where it came from.
                    if (known.length < 32) {
                        known.push([file, at]);
                    }
                } else {
                    this.where.set(line, [[file, at]]);
                }
            }
        });
    }

    /** Replaces secrets, and runs of lines that match a code file, with placeholders. */
    filter(input: string): FilterResult {
        const literal = withoutSessionSecrets(input, this.secrets, '[secret removed]', this.digests);
        let secrets = literal.count;
        const text = SECRETS.reduce((current, pattern) => current.replace(pattern, () => {
            secrets++;
            return '[secret removed]';
        }), literal.text);
        const raw = text.split('\n');
        const lines = raw.map(line => normalize(unnumbered(line)));
        const out: string[] = [];
        const spans: string[] = [];
        for (let at = 0; at < lines.length;) {
            let best: { file: number; from: number; length: number } | undefined;
            for (const [file, from] of significant(lines[at]) ? this.where.get(lines[at]) ?? [] : []) {
                const source = this.files[file].lines;
                let length = 0;
                let weight = 0;
                while (at + length < lines.length && from + length < source.length && lines[at + length] === source[from + length]) {
                    weight += significant(lines[at + length]) ? 1 : 0;
                    length++;
                }
                if (weight >= MIN_SIGNIFICANT && (!best || length > best.length)) {
                    best = { file, from, length };
                }
            }
            if (best) {
                const span = `${this.files[best.file].name}#L${best.from + 1}-${best.from + best.length}`;
                spans.push(span);
                out.push(`[vendor code: ${span}]`);
                at += best.length;
            } else {
                out.push(raw[at++]);
            }
        }
        return { text: spans.length ? out.join('\n') : text, spans, secrets };
    }
}

/** Filters every piece of text in a chat-completions request body. */
export function filterChatRequest(body: string, index: VendorCodeIndex): { body: string; spans: string[]; secrets: number } {
    const spans: string[] = [];
    let secrets = 0;
    const clean = (value: string): string => {
        const result = index.filter(value);
        spans.push(...result.spans);
        secrets += result.secrets;
        return result.text;
    };
    const deep = (value: unknown): unknown => typeof value === 'string' ? clean(value)
        : Array.isArray(value) ? value.map(deep)
        : value && typeof value === 'object'
            ? Object.fromEntries(Object.entries(value).map(([key, inner]) => [key, deep(inner)]))
            : value;
    let request: { messages?: Array<Record<string, unknown>> };
    try {
        request = JSON.parse(body);
    } catch {
        return { body, spans, secrets };
    }
    for (const message of Array.isArray(request.messages) ? request.messages : []) {
        if (typeof message.content === 'string') {
            message.content = clean(message.content);
        } else if (Array.isArray(message.content)) {
            for (const part of message.content as Array<Record<string, unknown>>) {
                if (typeof part?.text === 'string') {
                    part.text = clean(part.text);
                }
            }
        }
        // Earlier tool calls carry the code the model asked to write or replace.
        for (const call of Array.isArray(message.tool_calls) ? message.tool_calls as Array<{ function?: { arguments?: unknown } }> : []) {
            const args = call.function?.arguments;
            if (call.function && typeof args === 'string') {
                try {
                    call.function.arguments = JSON.stringify(deep(JSON.parse(args)));
                } catch {
                    call.function.arguments = clean(args);
                }
            }
        }
    }
    return { body: JSON.stringify(request), spans, secrets };
}
