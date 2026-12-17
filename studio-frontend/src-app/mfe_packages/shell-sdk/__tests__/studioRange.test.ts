import { describe, expect, it } from 'vitest';
import { defaultStudioRange, parseStudioRange, studioRangeAdmits } from '../index.js';

// The same cases as the backend's `studio_range_admits` (Cargo's semver).
describe("kit.json's studio range", () => {
  it('admits every Studio when the kit names none', () => {
    expect(studioRangeAdmits(undefined, '0.1.0')).toBe(true);
    expect(studioRangeAdmits(null, '9.9.9')).toBe(true);
  });

  it.each([
    ['^0.1', '0.1.0', true],
    ['^0.1', '0.1.7', true],
    ['^0.1', '0.2.0', false],
    ['0.1', '0.1.3', true],
    ['^1.2', '1.9.0', true],
    ['^1.2.3', '1.2.2', false],
    ['^0.0.3', '0.0.4', false],
    ['~0.1.2', '0.1.5', true],
    ['~0.1.2', '0.2.0', false],
    ['>=0.1.0, <0.3.0', '0.2.9', true],
    ['>=0.1.0, <0.3.0', '0.3.0', false],
    ['>0.1', '0.1.9', false],
    ['>0.1', '0.2.0', true],
    ['<=0.1', '0.1.9', true],
    ['<=0.1', '0.2.0', false],
    ['=0.1', '0.1.4', true],
    ['0.1.*', '0.1.4', true],
    ['0.*', '0.9.0', true],
    ['*', '3.0.0', true],
  ])('%s against %s: %s', (range, version, admits) => {
    expect(studioRangeAdmits(range, version)).toBe(admits);
  });

  it('admits a pre-release Studio only through a comparator that names one of the same version', () => {
    expect(studioRangeAdmits('^0.1', '0.2.0-rc.1')).toBe(false);
    expect(studioRangeAdmits('>=0.2.0-rc.0, <0.3.0', '0.2.0-rc.1')).toBe(true);
    expect(studioRangeAdmits('^0.2', '0.2.1-rc.1')).toBe(false);
  });

  it('reads what Cargo reads and nothing else', () => {
    expect(parseStudioRange('>=0.1.0, <0.3.0')).toHaveLength(2);
    for (const bad of ['', 'latest', '>=0.1.0 <0.3.0', '1.*.3', '>=0.*', '0.1-rc.1', '^']) {
      expect(parseStudioRange(bad), bad).toBeNull();
      expect(studioRangeAdmits(bad, '0.1.0'), bad).toBe(false);
    }
  });

  it('defaults to the line of the Studio a kit is built against', () => {
    expect(defaultStudioRange('0.1.0')).toBe('^0.1');
    expect(defaultStudioRange('1.4.2')).toBe('^1.4');
    expect(() => defaultStudioRange('next')).toThrow();
  });
});
