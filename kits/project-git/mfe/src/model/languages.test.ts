// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { codeBar, FALLBACK_COLOR, formatPercent, otherKinds, percents, type LanguageShare } from './languages';

const lang = (name: string, bytes: number, kind = 'programming'): LanguageShare => ({
  name,
  kind,
  bytes,
  files: 1,
  share: 0,
});

describe('percents', () => {
  it('adds up to exactly 100 with one decimal', () => {
    for (const values of [
      [1, 1, 1],
      [2, 1, 1, 1, 1, 1, 1],
      [9999, 1],
      [333, 333, 334],
      [7, 13, 29, 51],
    ]) {
      const p = percents(values);
      expect(Math.round(p.reduce((a, b) => a + b, 0) * 10)).toBe(1000);
      for (const v of p) expect(Math.round(v * 10)).toBeCloseTo(v * 10, 9);
    }
  });

  it('gives the leftover tenths to the biggest remainders, earlier first on a tie', () => {
    expect(percents([1, 1, 1])).toEqual([33.4, 33.3, 33.3]);
    expect(percents([1, 2])).toEqual([33.3, 66.7]);
  });

  it('is all zero for nothing', () => {
    expect(percents([0, 0])).toEqual([0, 0]);
    expect(percents([])).toEqual([]);
  });
});

describe('codeBar', () => {
  it('draws code only, biggest first, in linguist colors', () => {
    const bar = codeBar([lang('JSON', 5000, 'data'), lang('Vue', 200, 'markup'), lang('TypeScript', 800)]);
    expect(bar.map((s) => s.name)).toEqual(['TypeScript', 'Vue']);
    expect(bar.map((s) => s.percent)).toEqual([80, 20]);
    expect(bar[0].color).toBe('#3178c6');
  });

  it('folds what is past the top into Other', () => {
    const bar = codeBar([lang('A', 50), lang('B', 30), lang('C', 10), lang('D', 6), lang('E', 4)], 3);
    expect(bar.map((s) => s.name)).toEqual(['A', 'B', 'C', null]);
    expect(bar[3].bytes).toBe(10);
    expect(bar[3].color).toBe(FALLBACK_COLOR);
    expect(bar.reduce((a, s) => a + s.percent, 0)).toBeCloseTo(100, 9);
  });

  it('names one extra language rather than an Other of one', () => {
    const bar = codeBar([lang('A', 50), lang('B', 30), lang('C', 20)], 2);
    expect(bar.map((s) => s.name)).toEqual(['A', 'B', 'C']);
  });

  it('is empty without code', () => {
    expect(codeBar([lang('Markdown', 10, 'prose')])).toEqual([]);
  });
});

describe('otherKinds and formatPercent', () => {
  it('names config and prose apart, biggest first', () => {
    expect(otherKinds([lang('Rust', 1), lang('YAML', 5, 'data'), lang('Markdown', 9, 'prose')])).toEqual([
      'Markdown',
      'YAML',
    ]);
  });

  it('says <0.1% for a sliver that rounds to nothing', () => {
    expect(formatPercent({ percent: 72.3, bytes: 1 }, 'en')).toBe('72.3%');
    expect(formatPercent({ percent: 100, bytes: 1 }, 'en')).toBe('100%');
    expect(formatPercent({ percent: 0, bytes: 3 }, 'en')).toBe('<0.1%');
    expect(formatPercent({ percent: 0, bytes: 0 }, 'en')).toBe('0%');
  });
});
