// One workspace file, read for the backend's reviewed download (#1305).
//
// The control API's `readFile` (S2S token only, never the browser) hands the
// backend one regular file under the workspace root: its bytes, base64. The
// backend decides everything else (whether it is an archive, the limits, the
// review); this only refuses what is not one file inside the workspace. The
// backend hashes and sniffs the bytes it receives itself, so a session that
// answers something else gains nothing: the reviewer approved a hash.

import * as fs from 'fs/promises';
import * as path from 'path';

export type WorkspaceFileRead =
    | { readonly kind: 'file'; readonly size: number; readonly contentBase64: string }
    | { readonly kind: 'directory' }
    | { readonly kind: 'too_large'; readonly size: number }
    | { readonly kind: 'missing' }
    | { readonly kind: 'not_a_file' }
    | { readonly kind: 'outside' };

/**
 * `filePath` (relative to `root`, or absolute) at most `maxBytes`. A path
 * that leaves the root, through `..` or a symbolic link, is `outside`.
 */
export async function readWorkspaceFile(root: string, filePath: string, maxBytes: number): Promise<WorkspaceFileRead> {
    const trimmed = filePath.trim();
    if (!root || !trimmed) {
        return { kind: 'outside' };
    }
    let realRoot: string;
    let real: string;
    try {
        realRoot = await fs.realpath(root);
        real = await fs.realpath(path.resolve(realRoot, trimmed));
    } catch {
        return { kind: 'missing' };
    }
    const inside = path.relative(realRoot, real);
    if (!inside || inside.startsWith('..') || path.isAbsolute(inside)) {
        return { kind: 'outside' };
    }
    const stat = await fs.stat(real);
    if (stat.isDirectory()) {
        return { kind: 'directory' };
    }
    if (!stat.isFile()) {
        return { kind: 'not_a_file' };
    }
    if (stat.size > maxBytes) {
        return { kind: 'too_large', size: stat.size };
    }
    const bytes = await fs.readFile(real);
    if (bytes.length > maxBytes) {
        return { kind: 'too_large', size: bytes.length };
    }
    return { kind: 'file', size: bytes.length, contentBase64: bytes.toString('base64') };
}
