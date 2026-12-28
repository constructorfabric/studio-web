/** @jest-environment node */

import { execFileSync } from 'child_process';
import * as fs from 'fs';
import * as os from 'os';
import * as path from 'path';
import { VendorAnswerIndex, WITHHELD } from './glasshouse-answers';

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
});
