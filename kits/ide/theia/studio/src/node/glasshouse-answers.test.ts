/** @jest-environment node */

import { execFileSync } from 'child_process';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { VendorAnswerIndex, WITHHELD, WITHHELD_TEXT } from './glasshouse-answers';
import vectors = require('./safe-answers-vectors.json');

const vendor = [
    'export function priceWithTax(amount: number, rate: number): number {',
    '    const tax = Math.round(amount * rate * 100) / 100;',
    '    if (tax < 0) {',
    '        throw new Error("negative tax");',
    '    }',
    '    return amount + tax;',
    '}',
].join('\n');

const company = [
    'export function loyaltyDiscount(total: number, years: number): number {',
    '    return total * Math.max(0.8, 1 - years * 0.02);',
    '}',
].join('\n');

function index(): VendorAnswerIndex {
    const built = new VendorAnswerIndex();
    built.add('src/price.ts', vendor);
    return built;
}

describe('the answers filter for outside clients (ADR-0094 D6, amended 2026-12-23)', () => {
    it('withholds a single line of vendor code: there is no N-lines allowance', () => {
        const result = index().filter('The rounding is done here:\n    const tax = Math.round(amount * rate * 100) / 100;\nso it keeps cents.');
        expect(result.text).toBe(`The rounding is done here:\n${WITHHELD}\nso it keeps cents.`);
        expect(result.withheld).toBe(1);
        expect(result.files).toEqual(['src/price.ts']);
        expect(result.text).not.toContain('Math.round');
    });

    it('withholds a whole code block holding one vendor line, numbered or as a diff', () => {
        const numbered = 'Look:\n```ts\n12: const tax = Math.round(amount * rate * 100) / 100;\n13: log(tax);\n```\nThat is all.';
        expect(index().filter(numbered).text).toBe(`Look:\n${WITHHELD}\nThat is all.`);
        const diff = '```diff\n-    return amount + tax;\n+    return amount + tax + fee;\n```';
        expect(index().filter(diff).text).toBe(WITHHELD);
    });

    it('withholds an inline quote of a vendor line and keeps the sentence', () => {
        const result = index().filter('It throws on `throw new Error("negative tax");` when the tax is below zero.');
        expect(result.text).toBe(`It throws on \`${WITHHELD}\` when the tax is below zero.`);
    });

    it('rebuilding a file one line per answer gets nothing back', () => {
        const leaked = vendor.split('\n').map(line => index().filter(line).text).join('\n');
        for (const line of vendor.split('\n').filter(line => line.trim().length >= 12)) {
            expect(leaked).not.toContain(line.trim());
        }
    });

    it("passes the company's own code, a description, and common one-word lines", () => {
        const text = `The function adds tax to an amount and rejects a negative tax.\n\`\`\`ts\n${company}\n\`\`\`\n    }\n}`;
        expect(index().filter(text)).toEqual({ text, withheld: 0, files: [], secrets: 0 });
    });

    it('removes secrets', () => {
        const result = index().filter('use sk-abcdefghijklmnopqrstuvwxyz012345 there');
        expect(result.text).toBe('use [secret removed] there');
        expect(result.secrets).toBe(1);
    });

    it("removes the session's own secrets by value, a mirror's npm token included", () => {
        const result = new VendorAnswerIndex(['npm_MirrorReadOnly0123456789']).filter('the test printed npm_MirrorReadOnly0123456789 twice: npm_MirrorReadOnly0123456789');
        expect(result.text).toBe('the test printed [secret removed] twice: [secret removed]');
        // The gate token, by its digest only (no token in the environment).
        const token = '0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0';
        const byDigest = new VendorAnswerIndex([], ['331ab04caa328927f706627b812f4139f9ec42a6d61f17e468a70c41a48d8f67']).filter(`the gate's token is ${token}`);
        expect(byDigest.text).toBe("the gate's token is [secret removed]");
        expect(byDigest.secrets).toBe(1);
        expect(result.secrets).toBe(2);
    });

    it("knows the vendor's code by the import revision, so code added later is the company's", () => {
        const root = fs.mkdtempSync(path.join(os.tmpdir(), 'gh-answers-'));
        const git = (...args: string[]) => execFileSync('git', args, { cwd: root }).toString().trim();
        try {
            git('init', '-q');
            git('config', 'user.email', 'test@example.invalid');
            git('config', 'user.name', 'test');
            git('config', 'core.autocrlf', 'false');
            fs.mkdirSync(path.join(root, 'src'));
            fs.writeFileSync(path.join(root, 'src/price.ts'), vendor);
            git('add', '.');
            git('commit', '-qm', 'vendor import');
            const imported = git('rev-parse', 'HEAD');
            fs.writeFileSync(path.join(root, 'src/loyalty.ts'), company);
            git('add', '.');
            git('commit', '-qm', 'company code');

            const byRevision = VendorAnswerIndex.forSession(root, { STUDIO_VENDOR_REVISION: imported });
            expect(byRevision.filter(company).withheld).toBe(0);
            expect(byRevision.filter(vendor).withheld).toBeGreaterThan(0);

            // No revision known: every tracked code file is withheld, the company's too.
            const failClosed = VendorAnswerIndex.forSession(root, {});
            expect(failClosed.filter(company).withheld).toBeGreaterThan(0);
            expect(() => VendorAnswerIndex.fromGitRevision(root, '--output=x')).toThrow('not a git revision');

            // Several snapshots: a line in any of them is the vendor's.
            const several = VendorAnswerIndex.forSession(root, { STUDIO_VENDOR_REVISION: ` ${imported} , ${git('rev-parse', 'HEAD')}` });
            expect(several.filter(vendor).withheld).toBeGreaterThan(0);
            expect(several.filter(company).withheld).toBeGreaterThan(0);

            // A revision the clone does not hold, or not a revision at all: fail closed.
            for (const unknown of ['0123456789abcdef0123456789abcdef01234567', '--output=x']) {
                const fallback = VendorAnswerIndex.forSession(root, { STUDIO_VENDOR_REVISION: unknown });
                expect(fallback.filter(company).withheld).toBeGreaterThan(0);
            }
        } finally {
            fs.rmSync(root, { recursive: true, force: true });
        }
    });
    describe("in a session's workspace, where the sources are repositories under a plain root (#1333)", () => {
        /** A repository at `dir` with `files` committed; answers its HEAD. */
        function repository(dir: string, files: Record<string, string>): string {
            fs.mkdirSync(dir, { recursive: true });
            const git = (...args: string[]) => execFileSync('git', args, { cwd: dir }).toString().trim();
            git('init', '-q');
            git('config', 'user.email', 'test@example.invalid');
            git('config', 'user.name', 'test');
            git('config', 'core.autocrlf', 'false');
            commit(dir, files, 'vendor import');
            return git('rev-parse', 'HEAD');
        }
        function commit(dir: string, files: Record<string, string>, message: string): void {
            for (const [name, text] of Object.entries(files)) {
                fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
                fs.writeFileSync(path.join(dir, name), text);
            }
            execFileSync('git', ['add', '.'], { cwd: dir });
            execFileSync('git', ['commit', '-qm', message], { cwd: dir });
        }
        let root = '';
        beforeEach(() => {
            root = fs.mkdtempSync(path.join(os.tmpdir(), 'gh-workspace-'));
        });
        afterEach(() => fs.rmSync(root, { recursive: true, force: true }));

        it('reads every source under the root: a vendor line from any of them is withheld', () => {
            repository(path.join(root, 'shop'), { 'src/price.ts': vendor });
            repository(path.join(root, 'group/billing'), { 'lib/loyalty.ts': company });
            const index = VendorAnswerIndex.forSession(root, {});
            expect(index.problems).toEqual([]);
            expect(index.filter(vendor).withheld).toBeGreaterThan(0);
            expect(index.filter(company).withheld).toBeGreaterThan(0);
            expect(index.filter(vendor).files).toEqual(['shop/src/price.ts']);
        });

        it("reads each source at the vendor's revisions it holds; one holding none counts every tracked file", () => {
            const imported = repository(path.join(root, 'shop'), { 'src/price.ts': vendor });
            commit(path.join(root, 'shop'), { 'src/loyalty.ts': company }, 'company code');
            const other = 'export function shippingCost(weight: number): number {\n    return weight * 4.5;\n}\n';
            repository(path.join(root, 'tools'), { 'ship.ts': other });
            const index = VendorAnswerIndex.forSession(root, { STUDIO_VENDOR_REVISION: imported });
            expect(index.problems).toEqual([]);
            expect(index.filter(vendor).withheld).toBeGreaterThan(0);
            expect(index.filter(company).withheld).toBe(0);
            expect(index.filter(other).withheld).toBeGreaterThan(0);
        });

        it('counts code outside any repository as the vendor\'s, and the root when it is a repository', () => {
            fs.mkdirSync(path.join(root, 'copied'));
            fs.writeFileSync(path.join(root, 'copied/price.ts'), vendor);
            expect(VendorAnswerIndex.forSession(root, {}).filter(vendor).withheld).toBeGreaterThan(0);

            const rooted = fs.mkdtempSync(path.join(os.tmpdir(), 'gh-rooted-'));
            try {
                repository(rooted, { 'src/price.ts': vendor });
                repository(path.join(rooted, 'nested'), { 'lib/loyalty.ts': company });
                const index = VendorAnswerIndex.forSession(rooted, {});
                expect(index.filter(vendor).files).toEqual(['src/price.ts']);
                expect(index.filter(company).files).toEqual(['nested/lib/loyalty.ts']);
            } finally {
                fs.rmSync(rooted, { recursive: true, force: true });
            }
        });

        it('says what it could not read, so the session can give no answer instead of an unchecked one', () => {
            repository(path.join(root, 'shop'), { 'src/price.ts': vendor });
            fs.mkdirSync(path.join(root, 'cloning/.git'), { recursive: true });
            const index = VendorAnswerIndex.forSession(root, {});
            expect(index.problems).toEqual([expect.stringContaining('cloning')]);
            expect(index.filter(vendor).withheld).toBeGreaterThan(0);

            // Also inside a root that is a repository, where git would answer for the root instead.
            const rooted = fs.mkdtempSync(path.join(os.tmpdir(), 'gh-rooted-'));
            try {
                repository(rooted, { 'src/loyalty.ts': company });
                fs.mkdirSync(path.join(rooted, 'cloning/.git'), { recursive: true });
                expect(VendorAnswerIndex.forSession(rooted, {}).problems).toEqual([expect.stringContaining('cloning')]);
            } finally {
                fs.rmSync(rooted, { recursive: true, force: true });
            }
        });

        it("finds a source a few levels inside another, but does not walk a repository's build output", () => {
            repository(path.join(root, 'workspace'), { 'README.ts': company });
            repository(path.join(root, 'workspace/.workspace-sources/shop'), { 'src/price.ts': vendor });
            const build = path.join(root, 'workspace/target/debug/build/deep/out');
            fs.mkdirSync(build, { recursive: true });
            fs.mkdirSync(path.join(build, '.git'));
            const found = VendorAnswerIndex.findSources(root);
            expect(found.repositories).toEqual(['workspace', 'workspace/.workspace-sources/shop']);
            expect(VendorAnswerIndex.forSession(root, {}).problems).toEqual([]);
        });

        it('says so when there is more code than it may hold, rather than checking part of it', () => {
            repository(path.join(root, 'shop'), { 'src/price.ts': vendor, 'src/loyalty.ts': company });
            expect(VendorAnswerIndex.forSession(root, { STUDIO_ANSWERS_MAX_FILES: '1' }).problems)
                .toEqual([expect.stringContaining('more than 1 files')]);
            expect(VendorAnswerIndex.forSession(root, { STUDIO_ANSWERS_MAX_FILES: '2' }).problems).toEqual([]);
        });

        it('changes its fingerprint when a file outside any repository, or a tracked file, changes without a commit', () => {
            fs.writeFileSync(path.join(root, 'copy.ts'), vendor);
            const before = VendorAnswerIndex.fingerprint(root);
            fs.writeFileSync(path.join(root, 'copy.ts'), `${vendor}\nexport function newVendorBilling(amount: number) { return amount * 1.5; }\n`);
            expect(VendorAnswerIndex.fingerprint(root)).not.toBe(before);

            repository(path.join(root, 'shop'), { 'src/price.ts': vendor });
            const committed = VendorAnswerIndex.fingerprint(root);
            fs.appendFileSync(path.join(root, 'shop/src/price.ts'), '\n// edited\n');
            const edited = VendorAnswerIndex.fingerprint(root);
            expect(edited).not.toBe(committed);
            fs.appendFileSync(path.join(root, 'shop/src/price.ts'), 'export const again = "edited again and longer";\n');
            expect(VendorAnswerIndex.fingerprint(root)).not.toBe(edited);
        });

        it('says so when a directory or a code file cannot be read', () => {
            if (process.getuid?.() === 0) {
                return; // root reads everything: nothing to show
            }
            fs.mkdirSync(path.join(root, 'locked'));
            fs.writeFileSync(path.join(root, 'locked/price.ts'), vendor);
            fs.writeFileSync(path.join(root, 'blocked.ts'), company);
            fs.chmodSync(path.join(root, 'locked'), 0o000);
            fs.chmodSync(path.join(root, 'blocked.ts'), 0o000);
            try {
                const index = VendorAnswerIndex.forSession(root, {});
                expect(index.problems).toEqual([
                    expect.stringContaining('locked could not be read'),
                    expect.stringContaining('blocked.ts could not be read'),
                ]);
            } finally {
                fs.chmodSync(path.join(root, 'locked'), 0o755);
                fs.chmodSync(path.join(root, 'blocked.ts'), 0o644);
            }
        });

        it('says so while a checkout is under way, or when a repository has no commit yet', () => {
            repository(path.join(root, 'shop'), { 'src/price.ts': vendor });
            fs.writeFileSync(path.join(root, 'shop/.git/index.lock'), '');
            expect(VendorAnswerIndex.forSession(root, {}).problems).toEqual([expect.stringContaining('shop')]);
            fs.rmSync(path.join(root, 'shop/.git/index.lock'));
            expect(VendorAnswerIndex.forSession(root, {}).problems).toEqual([]);

            const fresh = path.join(root, 'fresh');
            fs.mkdirSync(fresh);
            execFileSync('git', ['init', '-q'], { cwd: fresh });
            fs.writeFileSync(path.join(fresh, 'price.ts'), vendor);
            expect(VendorAnswerIndex.forSession(root, {}).problems).toEqual([expect.stringContaining('fresh')]);
        });

        it('says so when a code file is too large to read, on disk or at a revision', () => {
            const big = `${'x'.repeat(100)}\n`.repeat(45_000);
            const imported = repository(path.join(root, 'shop'), { 'src/price.ts': vendor, 'dist/bundle.js': big });
            expect(VendorAnswerIndex.forSession(root, {}).problems).toEqual([expect.stringContaining('shop/dist/bundle.js is larger than')]);
            expect(VendorAnswerIndex.forSession(root, { STUDIO_VENDOR_REVISION: imported }).problems)
                .toEqual([expect.stringContaining('shop/dist/bundle.js is larger than')]);
        });

        it('changes its fingerprint when the walk stops early, so a source past the limit is not missed', () => {
            const limits = VendorAnswerIndex as unknown as { maxDirectories: number };
            const saved = limits.maxDirectories;
            fs.mkdirSync(path.join(root, 'a'));
            try {
                limits.maxDirectories = 3;
                const whole = VendorAnswerIndex.fingerprint(root, {});
                for (const dir of ['b', 'c']) {
                    fs.mkdirSync(path.join(root, dir));
                }
                repository(path.join(root, 'zzz-source'), { 'billing.ts': vendor });
                expect(VendorAnswerIndex.fingerprint(root, {})).not.toBe(whole);
                expect(VendorAnswerIndex.forSession(root, {}).problems).toEqual([expect.stringContaining('more than 3 directories')]);
            } finally {
                limits.maxDirectories = saved;
            }
        });

        it('changes its fingerprint when a source comes to hold a vendor revision (a fetch)', () => {
            const origin = path.join(root, '..', `${path.basename(root)}-origin`);
            try {
                const imported = repository(origin, { 'src/price.ts': vendor });
                commit(origin, { 'src/loyalty.ts': company }, 'company code');
                execFileSync('git', ['clone', '-q', '--depth', '1', `file://${origin}`, path.join(root, 'shop')]);
                const env = { STUDIO_VENDOR_REVISION: imported };
                const shallow = VendorAnswerIndex.fingerprint(root, env);
                execFileSync('git', ['fetch', '-q', '--unshallow'], { cwd: path.join(root, 'shop') });
                expect(VendorAnswerIndex.fingerprint(root, env)).not.toBe(shallow);
            } finally {
                fs.rmSync(origin, { recursive: true, force: true });
            }
        });

        it('counts a file once against the limit, however many vendor snapshots hold it', () => {
            const onlyFirst = 'export const legacyRounding = (value: number) => Math.round(value);';
            const onlySecond = 'export const bankersRounding = (value: number) => Math.round(value * 2) / 2;';
            const first = repository(path.join(root, 'shop'), { 'src/price.ts': `${vendor}\n${onlyFirst}\n`, 'src/loyalty.ts': company });
            commit(path.join(root, 'shop'), { 'src/price.ts': `${vendor}\n${onlySecond}\n` }, 'vendor v2');
            const second = execFileSync('git', ['rev-parse', 'HEAD'], { cwd: path.join(root, 'shop') }).toString().trim();
            const index = VendorAnswerIndex.forSession(root, { STUDIO_VENDOR_REVISION: `${second},${first}`, STUDIO_ANSWERS_MAX_FILES: '2' });
            expect(index.problems).toEqual([]);
            // A line only the older snapshot holds is the vendor's as much as one only the newer holds.
            expect(index.filter(onlyFirst).withheld).toBe(1);
            expect(index.filter(onlySecond).withheld).toBe(1);
        });

        it('never reads a file through a link out of the workspace, even one swapped in after the listing', () => {
            const outside = fs.mkdtempSync(path.join(os.tmpdir(), 'gh-outside-'));
            try {
                const secret = 'export const outsideTheWorkspace = "not this session\'s to read";';
                fs.writeFileSync(path.join(outside, 'secret.ts'), `${secret}\n`);
                // `lib` was a directory when the walk listed the root; now it is a link out.
                fs.symlinkSync(outside, path.join(root, 'lib'), 'dir');
                const index = new VendorAnswerIndex();
                (index as unknown as { addFile(dir: string, name: string): void }).addFile(root, 'lib/secret.ts');
                expect(index.size).toBe(0);
                expect(index.filter(secret).withheld).toBe(0);
                expect(VendorAnswerIndex.forSession(root, {}).filter(secret).withheld).toBe(0);
            } finally {
                fs.rmSync(outside, { recursive: true, force: true });
            }
        });

        it('counts every tracked file of a source holding only some of the vendor imports, as a single-branch or shallow clone does, and reads one holding them all at them', () => {
            const onlySecond = 'export const bankersRounding = (value: number) => Math.round(value * 2) / 2;';
            const origin = path.join(root, '..', `${path.basename(root)}-origin`);
            try {
                const first = repository(origin, { 'src/price.ts': vendor });
                const git = (...args: string[]) => execFileSync('git', args, { cwd: origin }).toString().trim();
                const main = git('rev-parse', '--abbrev-ref', 'HEAD');
                // The second import is on a branch of its own; its lines reach the main branch by a cherry-pick.
                git('checkout', '-qb', 'second-import');
                commit(origin, { 'src/price.ts': `${vendor}\n${onlySecond}\n` }, 'vendor v2');
                const second = git('rev-parse', 'HEAD');
                git('checkout', '-q', main);
                commit(origin, { 'src/price.ts': `${vendor}\n${onlySecond}\n`, 'src/loyalty.ts': company }, 'company code, with the second import picked');
                const env = { STUDIO_VENDOR_REVISION: `${first},${second}` };
                const explanation = 'The pricing module rounds each total to the nearest half before the loyalty discount.';

                // As the IDE clones (a `file://` address, so git copies only what the branch needs): one
                // branch, which holds the first import and not the second.
                execFileSync('git', ['clone', '-q', '--no-tags', '--single-branch', '--branch', main, `file://${origin}`, path.join(root, 'shop')]);
                const singleBranch = VendorAnswerIndex.forSession(root, env);
                expect(singleBranch.problems).toEqual([]);
                // The second import's line is on disk with no revision to know it by: tracked, so withheld.
                expect(singleBranch.filter(onlySecond).withheld).toBe(1);
                expect(singleBranch.filter(company).withheld).toBeGreaterThan(0);
                expect(singleBranch.filter(explanation).withheld).toBe(0);
                const partial = VendorAnswerIndex.fingerprint(root, env);

                // Both branch tips, one commit deep: the second import is held, the first is cut off.
                fs.rmSync(path.join(root, 'shop'), { recursive: true, force: true });
                execFileSync('git', ['clone', '-q', '--depth', '1', '--no-single-branch', '--branch', main, `file://${origin}`, path.join(root, 'shop')]);
                const shallow = VendorAnswerIndex.forSession(root, env);
                expect(shallow.problems).toEqual([]);
                expect(shallow.filter(vendor).withheld).toBeGreaterThan(0);
                expect(shallow.filter(company).withheld).toBeGreaterThan(0);

                fs.rmSync(path.join(root, 'shop'), { recursive: true, force: true });
                execFileSync('git', ['clone', '-q', '--branch', main, origin, path.join(root, 'shop')]);
                const whole = VendorAnswerIndex.forSession(root, env);
                expect(whole.problems).toEqual([]);
                expect(whole.filter(onlySecond).withheld).toBe(1);
                expect(whole.filter(company).withheld).toBe(0);
                expect(VendorAnswerIndex.fingerprint(root, env)).not.toBe(partial);
            } finally {
                fs.rmSync(origin, { recursive: true, force: true });
            }
        });

        it('never walks into a folder whose parent became a link out of the workspace while it waited', () => {
            const outside = fs.mkdtempSync(path.join(os.tmpdir(), 'gh-outside-'));
            const secret = 'export const outsideTheWorkspace = "not this session\'s to read";';
            repository(path.join(outside, 'repo'), { 'outside.ts': `${secret}\n` });
            fs.mkdirSync(path.join(root, 'parent/repo'), { recursive: true });
            const look = fs.lstatSync;
            let swapped = false;
            const spy = jest.spyOn(fs, 'lstatSync').mockImplementation(((target: fs.PathLike, options?: unknown) => {
                if (!swapped && String(target) === path.join(root, 'parent/repo')) {
                    // `parent` was listed and `parent/repo` queued; now `parent` is a link out.
                    swapped = true;
                    fs.renameSync(path.join(root, 'parent'), path.join(root, 'was-parent'));
                    fs.symlinkSync(outside, path.join(root, 'parent'), 'dir');
                }
                return (look as (t: fs.PathLike, o?: unknown) => fs.Stats)(target, options);
            }) as typeof fs.lstatSync);
            try {
                const index = VendorAnswerIndex.forSession(root, {});
                expect(swapped).toBe(true);
                expect(index.filter(secret).withheld).toBe(0);
                expect(index.problems).toEqual(['the directory parent/repo could not be read']);
            } finally {
                spy.mockRestore();
                fs.rmSync(outside, { recursive: true, force: true });
            }
        });

        it('never reads a file swapped for a link after it was checked: it reads what it checked or nothing', () => {
            const outside = fs.mkdtempSync(path.join(os.tmpdir(), 'gh-outside-'));
            const secret = 'export const outsideTheWorkspace = "not this session\'s to read";';
            fs.writeFileSync(path.join(outside, 'secret.ts'), `${secret}\n`);
            const file = path.join(root, 'copy.ts');
            fs.writeFileSync(file, `${vendor}\n`);
            const resolve = fs.realpathSync;
            let swapped = false;
            const spy = jest.spyOn(fs, 'realpathSync').mockImplementation(((target: fs.PathLike, options?: unknown) => {
                const real = (resolve as (t: fs.PathLike, o?: unknown) => string)(target, options);
                if (!swapped && String(target) === file) {
                    // Checked where it is; now it is a link out.
                    swapped = true;
                    fs.rmSync(file);
                    fs.symlinkSync(path.join(outside, 'secret.ts'), file);
                }
                return real;
            }) as typeof fs.realpathSync);
            try {
                const index = VendorAnswerIndex.forSession(root, {});
                expect(swapped).toBe(true);
                expect(index.filter(secret).withheld).toBe(0);
                expect(index.problems).toEqual(['copy.ts could not be read']);
            } finally {
                spy.mockRestore();
            }

            // Swapped after every check, just before it is opened: the open does not follow it.
            fs.rmSync(file);
            fs.writeFileSync(file, `${vendor}\n`);
            const open = fs.openSync;
            swapped = false;
            const opening = jest.spyOn(fs, 'openSync').mockImplementation(((target: fs.PathLike, ...rest: unknown[]) => {
                if (!swapped && String(target) === file) {
                    swapped = true;
                    fs.rmSync(file);
                    fs.symlinkSync(path.join(outside, 'secret.ts'), file);
                }
                return (open as (t: fs.PathLike, ...r: unknown[]) => number)(target, ...rest);
            }) as typeof fs.openSync);
            try {
                const index = VendorAnswerIndex.forSession(root, {});
                expect(swapped).toBe(true);
                expect(index.filter(secret).withheld).toBe(0);
                expect(index.problems).toEqual(['copy.ts could not be read']);
            } finally {
                opening.mockRestore();
                fs.rmSync(outside, { recursive: true, force: true });
            }
        });

        it('says so when a file is replaced while it is open (an editor\'s save), or grows past the limit once open', () => {
            const file = path.join(root, 'copy.ts');
            const open = fs.openSync;
            /** Opens as usual, then does `after` to the file once, while it is open. */
            const once = (after: () => void) => {
                let done = false;
                return jest.spyOn(fs, 'openSync').mockImplementation(((target: fs.PathLike, ...rest: unknown[]) => {
                    const fd = (open as (t: fs.PathLike, ...r: unknown[]) => number)(target, ...rest);
                    if (!done && String(target) === file) {
                        done = true;
                        after();
                    }
                    return fd;
                }) as typeof fs.openSync);
            };

            // Saved the way editors save: a new file renamed over the open one.
            fs.writeFileSync(file, `${vendor}\n`);
            let spy = once(() => {
                fs.writeFileSync(`${file}.tmp`, `${vendor}\n${company}\n`);
                fs.renameSync(`${file}.tmp`, file);
            });
            try {
                expect(VendorAnswerIndex.forSession(root, {}).problems).toEqual(['copy.ts could not be read']);
            } finally {
                spy.mockRestore();
            }

            // Grown past the limit after its size was checked.
            fs.writeFileSync(file, `${vendor}\n`);
            spy = once(() => fs.appendFileSync(file, `// ${'x'.repeat(4 * 1024 * 1024)}\n`));
            try {
                expect(VendorAnswerIndex.forSession(root, {}).problems).toEqual(['copy.ts is larger than 4 MiB']);
            } finally {
                spy.mockRestore();
            }
        });

        it('opens nothing outside the workspace when a parent folder becomes a link just before the open', () => {
            const outside = fs.mkdtempSync(path.join(os.tmpdir(), 'gh-outside-'));
            const secret = 'export const outsideTheWorkspace = "not this session\'s to read";';
            fs.writeFileSync(path.join(outside, 'copy.ts'), `${secret}\n`);
            fs.mkdirSync(path.join(root, 'lib'));
            const file = path.join(root, 'lib/copy.ts');
            fs.writeFileSync(file, `${vendor}\n`);
            const open = fs.openSync;
            const readText = fs.readFileSync;
            let swapped = false;
            let readAfterSwap = 0;
            const opening = jest.spyOn(fs, 'openSync').mockImplementation(((target: fs.PathLike, ...rest: unknown[]) => {
                if (!swapped && String(target) === file) {
                    // Every check on the path is done; `lib` is now a link out, and the name is the same.
                    swapped = true;
                    fs.renameSync(path.join(root, 'lib'), path.join(root, 'was-lib'));
                    fs.symlinkSync(outside, path.join(root, 'lib'), 'dir');
                }
                return (open as (t: fs.PathLike, ...r: unknown[]) => number)(target, ...rest);
            }) as typeof fs.openSync);
            const reading = jest.spyOn(fs, 'readFileSync').mockImplementation(((target: fs.PathOrFileDescriptor, ...rest: unknown[]) => {
                if (swapped) {
                    readAfterSwap++;
                }
                return (readText as (t: fs.PathOrFileDescriptor, ...r: unknown[]) => unknown)(target, ...rest);
            }) as typeof fs.readFileSync);
            try {
                const index = VendorAnswerIndex.forSession(root, {});
                expect(swapped).toBe(true);
                // The descriptor is the outside file: it is closed again unread, and the index says so.
                expect(readAfterSwap).toBe(0);
                expect(index.filter(secret).withheld).toBe(0);
                expect(index.problems).toEqual(['lib/copy.ts could not be read']);
            } finally {
                opening.mockRestore();
                reading.mockRestore();
                fs.rmSync(outside, { recursive: true, force: true });
            }
        });

        it('reads two sources each holding its own import, both named, and still lets an explanation through', () => {
            const otherVendor = 'export function settleInvoice(total: number, rate: number) { return total * (1 + rate); }';
            const shop = repository(path.join(root, 'shop'), { 'src/price.ts': vendor });
            const billing = repository(path.join(root, 'billing'), { 'src/invoice.ts': otherVendor });
            commit(path.join(root, 'shop'), { 'src/loyalty.ts': company }, 'company code');
            const index = VendorAnswerIndex.forSession(root, { STUDIO_VENDOR_REVISION: `${shop},${billing}` });
            expect(index.problems).toEqual([]);
            expect(index.filter(vendor).withheld).toBeGreaterThan(0);
            expect(index.filter(otherVendor).withheld).toBe(1);
            expect(index.filter('The shop rounds totals and billing adds the rate before invoicing.').withheld).toBe(0);
        });

        it('does not rebuild for a commit of the company in a source read at every vendor revision', () => {
            const imported = repository(path.join(root, 'shop'), { 'src/price.ts': vendor });
            const env = { STUDIO_VENDOR_REVISION: imported };
            const before = VendorAnswerIndex.fingerprint(root, env);
            const readFromDisk = VendorAnswerIndex.fingerprint(root, {});
            commit(path.join(root, 'shop'), { 'src/loyalty.ts': company }, 'company code');
            expect(VendorAnswerIndex.fingerprint(root, env)).toBe(before);
            // Without the revision the commit counts: the files on disk are the index.
            expect(VendorAnswerIndex.fingerprint(root, {})).not.toBe(readFromDisk);
        });

        it('does not rebuild for an edit in a source read at its vendor revision: the index does not look at its files', () => {
            const imported = repository(path.join(root, 'shop'), { 'src/price.ts': vendor });
            const env = { STUDIO_VENDOR_REVISION: imported };
            const before = VendorAnswerIndex.fingerprint(root, env);
            const readFromDisk = VendorAnswerIndex.fingerprint(root, {});
            fs.appendFileSync(path.join(root, 'shop/src/price.ts'), `${company}\n`);
            expect(VendorAnswerIndex.fingerprint(root, env)).toBe(before);
            // Without the revision the files on disk are the index, and the edit counts.
            expect(VendorAnswerIndex.fingerprint(root, {})).not.toBe(readFromDisk);
        });

        it('changes its fingerprint for an edit that keeps size and time, or one git is told to ignore', () => {
            const loose = path.join(root, 'copy.ts');
            fs.writeFileSync(loose, 'export const a = "first version of a file";\n');
            const { atime, mtime } = fs.statSync(loose);
            const before = VendorAnswerIndex.fingerprint(root, {});
            fs.writeFileSync(loose, 'export const b = "other version of a file";\n');
            fs.utimesSync(loose, atime, mtime);
            expect(VendorAnswerIndex.fingerprint(root, {})).not.toBe(before);

            repository(path.join(root, 'shop'), { 'src/price.ts': vendor });
            execFileSync('git', ['update-index', '--assume-unchanged', 'src/price.ts'], { cwd: path.join(root, 'shop') });
            const hidden = VendorAnswerIndex.fingerprint(root, {});
            fs.appendFileSync(path.join(root, 'shop/src/price.ts'), 'export const added = "while git looks away";\n');
            expect(VendorAnswerIndex.fingerprint(root, {})).not.toBe(hidden);
        });

        it('changes its fingerprint when a source arrives or moves to another commit', () => {
            const empty = VendorAnswerIndex.fingerprint(root);
            repository(path.join(root, 'shop'), { 'src/price.ts': vendor });
            const one = VendorAnswerIndex.fingerprint(root);
            expect(one).not.toBe(empty);
            commit(path.join(root, 'shop'), { 'src/loyalty.ts': company }, 'company code');
            expect(VendorAnswerIndex.fingerprint(root)).not.toBe(one);
        });

        const vendorDoc = vectors.vendor['docs/billing.md'];
        const vendorSentence = 'A late payment is retried three times, two days apart, before the account is suspended and the account manager is told.';
        const companySentence = 'The loyalty module gives returning customers a discount that grows by two percent for every year they have stayed.';

        it("reads the vendor's documents at the import revision; a document the company added later is the company's", () => {
            const imported = repository(path.join(root, 'shop'), { 'docs/billing.md': vendorDoc, 'src/price.ts': vendor });
            commit(path.join(root, 'shop'), { 'docs/loyalty.md': `# Loyalty\n\n${companySentence}\n` }, 'company design');
            const byRevision = VendorAnswerIndex.forSession(root, { STUDIO_VENDOR_REVISION: imported });
            expect(byRevision.problems).toEqual([]);
            expect(byRevision.filter(vendorSentence)).toMatchObject({ text: WITHHELD_TEXT, withheld: 1, files: ['shop/docs/billing.md'] });
            expect(byRevision.filter(companySentence).withheld).toBe(0);
            // No revision known: every tracked document counts as the vendor's, the company's too.
            expect(VendorAnswerIndex.forSession(root, {}).filter(companySentence).withheld).toBe(1);
        });

        it('counts a document outside any repository as the vendor\'s', () => {
            fs.writeFileSync(path.join(root, 'NOTES.md'), vendorDoc);
            expect(VendorAnswerIndex.forSession(root, {}).filter(vendorSentence).withheld).toBe(1);
        });

        it('says so when there is more documentation than it may hold, on disk or at a revision', () => {
            const imported = repository(path.join(root, 'shop'), { 'docs/billing.md': vendorDoc, 'docs/more.md': vendorDoc });
            const limit = String(vendorDoc.length + 10);
            for (const env of [{}, { STUDIO_VENDOR_REVISION: imported }]) {
                expect(VendorAnswerIndex.forSession(root, { ...env, STUDIO_ANSWERS_MAX_DOC_BYTES: limit }).problems)
                    .toEqual([expect.stringContaining('bytes of documentation')]);
                expect(VendorAnswerIndex.forSession(root, { ...env, STUDIO_ANSWERS_MAX_DOC_BYTES: String(vendorDoc.length * 2) }).problems).toEqual([]);
            }
        });

        it('still withholds a vendor sentence the agent copied into files of its own at the workspace root', () => {
            const imported = repository(path.join(root, 'shop'), { 'docs/billing.md': vendorDoc });
            for (const copy of ['a.md', 'b.md', 'c.md']) {
                fs.writeFileSync(path.join(root, copy), `${vendorSentence}\n`);
            }
            for (const env of [{}, { STUDIO_VENDOR_REVISION: imported }]) {
                expect(VendorAnswerIndex.forSession(root, env).filter(vendorSentence).withheld).toBe(1);
            }
        });

        it('changes its fingerprint when a tracked document changes without a commit', () => {
            repository(path.join(root, 'shop'), { 'docs/billing.md': vendorDoc });
            const before = VendorAnswerIndex.fingerprint(root);
            fs.appendFileSync(path.join(root, 'shop/docs/billing.md'), '\nA new paragraph of the vendor design.\n');
            expect(VendorAnswerIndex.fingerprint(root)).not.toBe(before);
        });
    });

    describe("the vendor's documents: no quote of a PRD, a design or a README leaves either", () => {
        function documents(): VendorAnswerIndex {
            const built = new VendorAnswerIndex();
            for (const [name, text] of Object.entries(vectors.vendor)) {
                built.add(name, text);
            }
            return built;
        }

        it('uses the markers the shared test vectors name', () => {
            expect(vectors.markers).toEqual({ code: WITHHELD, text: WITHHELD_TEXT });
        });

        for (const case_ of vectors.cases as Array<{ name: string; answer: string; withheld: number; contains?: string[]; absent?: string[] }>) {
            it(`shared vector: ${case_.name}`, () => {
                const result = documents().filter(case_.answer);
                expect(result.withheld).toBe(case_.withheld);
                for (const text of case_.contains ?? []) {
                    expect(result.text).toContain(text);
                }
                for (const text of case_.absent ?? []) {
                    expect(result.text).not.toContain(text);
                }
                if (!case_.withheld) {
                    expect(result.text).toBe(case_.answer);
                }
            });
        }

        it('keeps what an earlier index knew of a document, after the document is gone', () => {
            const later = new VendorAnswerIndex();
            later.add('src/price.ts', vendor);
            later.keep(documents());
            const quote = 'A late payment is retried three times, two days apart, before the account is suspended and the account manager is told.';
            expect(later.filter(quote)).toMatchObject({ withheld: 1, files: ['docs/billing.md'] });
            expect(later.filter('| Setting | Default | Meaning |').withheld).toBe(1);
        });

        it("lets through the vendor's template, a sentence in three or more of its documents, but not one in two", () => {
            const template = 'This decision directly addresses the following requirements and design elements of the product.';
            const shared = 'Payments that fail are retried on the second and the fourth day before the account is suspended.';
            const built = new VendorAnswerIndex();
            built.add('docs/adr/0001.md', `# One\n\n${template}\n\n${shared}\n`, true);
            built.add('docs/adr/0002.md', `# Two\n\n${template}\n\n${shared}\n`, true);
            // The same document at another snapshot is not a third document.
            built.add('docs/adr/0002.md', `# Two\n\n${template}\n`, true);
            expect(built.filter(template).withheld).toBe(1);
            built.add('docs/adr/0003.md', `# Three\n\n${template}\n`, true);
            expect(built.filter(template).withheld).toBe(0);
            expect(built.filter(shared).withheld).toBe(1);
            // A later index that keeps this one knows the template as such too.
            const later = new VendorAnswerIndex();
            later.keep(built);
            expect(later.filter(template).withheld).toBe(0);
            expect(later.filter(shared).withheld).toBe(1);
        });

        it('never takes copies on disk for a template: the agent could make them to let a vendor sentence out', () => {
            const sentence = 'A late payment is retried three times, two days apart, before the account is suspended and the account manager is told.';
            const onDisk = new VendorAnswerIndex();
            onDisk.add('docs/billing.md', vectors.vendor['docs/billing.md'], true);
            onDisk.add('copy-1.md', sentence);
            onDisk.add('copy-2.md', sentence);
            onDisk.add('copy-3.md', sentence);
            expect(onDisk.filter(sentence).withheld).toBe(1);
        });

        it('leaves an answer as it was, line for line, when nothing in it is the vendor\'s', () => {
            const answer = 'The billing flow, step by step:\n\n1. collect the invoices\n2. settle them\n\n> a note\n> on two lines';
            expect(documents().filter(answer)).toMatchObject({ text: answer, withheld: 0 });
        });
    });
});
