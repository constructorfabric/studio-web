import { describe, expect, it } from 'vitest';
import {
  compareVersions,
  compatibleLine,
  parseRange,
  parseVersion,
  satisfies,
  SHARED_MODULES,
  SHARED_SINGLETONS,
  sharedMismatches,
} from '../index.js';
import { sharedExternals } from '../vite.js';

const order = (a: string, b: string) => compareVersions(parseVersion(a)!, parseVersion(b)!);

describe('versions', () => {
  it('reads SemVer, with or without a pre-release', () => {
    expect(parseVersion('19.2.4')).toEqual({ major: 19, minor: 2, patch: 4, pre: [] });
    expect(parseVersion('0.2.0-alpha.15')).toEqual({ major: 0, minor: 2, patch: 0, pre: ['alpha', 15] });
    expect(parseVersion('v1.0.0+build.1')?.major).toBe(1);
    expect(parseVersion('19.2')).toBeNull();
    expect(parseVersion('^19.2.4')).toBeNull();
  });

  it('orders by SemVer precedence', () => {
    expect(order('1.0.0', '1.0.1')).toBeLessThan(0);
    expect(order('1.0.0-alpha', '1.0.0')).toBeLessThan(0);
    expect(order('0.2.0-alpha.9', '0.2.0-alpha.15')).toBeLessThan(0);
    expect(order('1.0.0-alpha.1', '1.0.0-alpha.beta')).toBeLessThan(0);
    expect(order('1.0.0-rc.1', '1.0.0-beta.11')).toBeGreaterThan(0);
    expect(order('2.0.0', '2.0.0')).toBe(0);
  });
});

describe('ranges', () => {
  it('holds every comparator of a set, and any set of alternatives', () => {
    expect(satisfies('19.2.4', '>=19.0.0 <20.0.0')).toBe(true);
    expect(satisfies('20.0.0', '>=19.0.0 <20.0.0')).toBe(false);
    expect(satisfies('18.3.1', '>=19.0.0 <20.0.0')).toBe(false);
    expect(satisfies('18.3.1', '>=18.0.0 <19.0.0 || >=19.0.0 <20.0.0')).toBe(true);
    expect(satisfies('1.2.3', '1.2.3')).toBe(true);
  });

  it('counts a pre-release by its precedence', () => {
    expect(satisfies('0.2.0-alpha.15', '>=0.2.0-0 <0.3.0')).toBe(true);
    expect(satisfies('0.2.7', '>=0.2.0-0 <0.3.0')).toBe(true);
    expect(satisfies('0.3.0-alpha.1', '>=0.2.0-0 <0.3.0')).toBe(false);
    expect(satisfies('0.1.9', '>=0.2.0-0 <0.3.0')).toBe(false);
  });

  it('admits nothing that does not read', () => {
    expect(parseRange('^19')).toBeNull();
    expect(parseRange('')).toBeNull();
    expect(satisfies('19.2.4', 'latest')).toBe(false);
    expect(satisfies('next', '>=19.0.0')).toBe(false);
  });
});

describe('the contract', () => {
  it('names each singleton once, with a range that reads', () => {
    expect(new Set(SHARED_MODULES).size).toBe(SHARED_MODULES.length);
    for (const range of Object.values(SHARED_SINGLETONS)) expect(parseRange(range)).not.toBeNull();
  });

  it('keeps each range on one line of compatible versions: from inside it to the next one', () => {
    for (const [module, range] of Object.entries(SHARED_SINGLETONS)) {
      const sets = parseRange(range)!;
      expect(sets, module).toHaveLength(1);
      const lower = sets[0].find((c) => c.op === '>=')?.version;
      const upper = sets[0].find((c) => c.op === '<')?.version;
      expect(lower && upper, module).toBeTruthy();
      const next = lower!.major > 0 ? `${lower!.major + 1}.0.0` : `0.${lower!.minor + 1}.0`;
      expect(`${upper!.major}.${upper!.minor}.${upper!.patch}`, module).toBe(next);
      expect(upper!.pre, module).toEqual([]);
    }
  });

  it('is what a bundle leaves external', () => {
    expect(sharedExternals()).toEqual([...SHARED_MODULES]);
    sharedExternals().push('lodash');
    expect(sharedExternals()).not.toContain('lodash');
  });

  it('names a bundle built against another line, and only that', () => {
    expect(
      sharedMismatches({
        react: '18.3.1',
        'react-dom': '19.2.4',
        '@gears-frontx/mfes': '0.5.0',
        'lucide-react': '0.1.0',
        '@tanstack/react-query': 'workspace:*',
      }),
    ).toEqual([
      { module: 'react', version: '18.3.1', range: SHARED_SINGLETONS.react },
      { module: '@gears-frontx/mfes', version: '0.5.0', range: SHARED_SINGLETONS['@gears-frontx/mfes'] },
    ]);
  });

  it('reads a compatible line', () => {
    expect(compatibleLine('19.2.4')).toBe('19');
    expect(compatibleLine('0.4.0')).toBe('0.4');
    expect(compatibleLine('^0.2.0-alpha.1')).toBe('0.2');
    expect(compatibleLine('latest')).toBeNull();
  });
});
