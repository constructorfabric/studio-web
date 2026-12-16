import { describe, expect, it } from 'vitest';
import { ruleRows } from './QualityView';

describe('rule rows', () => {
  it('joins findings per rule and gate with the calibration, most findings first', () => {
    const rows = ruleRows(
      { findings: { total: 3, block: 2, advise: 1, by_rule: { 'link.resolves (block)': 2, 'contradiction.value (advise)': 1 } } },
      {
        rules: {
          'contradiction.value': { real: 10, not: 0, unsure: 0, decided: 10, precision: 1, precision_lower_95: 0.72, may_block: true },
          'stale.superseded': { real: 1, not: 1, unsure: 0, decided: 2, precision: 0.5, precision_lower_95: 0.09, may_block: false },
        },
        threshold: { min_labels: 10, min_precision_lower: 0.7 },
      }
    );
    expect(rows.map((r) => [r.rule, r.gate, r.findings, r.mayBlock])).toEqual([
      ['link.resolves', 'block', 2, false],
      ['contradiction.value', 'advise', 1, true],
      ['stale.superseded', '', 0, false],      // labelled, no finding now
    ]);
  });

  it('carries the gate now, the override the project set and the suggestion the labels make', () => {
    const rows = ruleRows(
      { findings: { total: 12, block: 12, advise: 0, by_rule: { 'anchor.resolves (block)': 12 } } },
      {
        rules: {
          'anchor.resolves': {
            real: 2, not: 10, unsure: 0, decided: 12, precision: 0.17, precision_lower_95: 0.05, precision_upper_95: 0.45,
            may_block: false, gate: 'block', overridden_by: null,
            suggest: { gate: 'advise', why: '10 of 12 findings labelled not real: precision at most 45%' },
          },
          'link.resolves': {
            real: 0, not: 0, unsure: 0, decided: 0, precision: null, precision_lower_95: 0, may_block: false,
            gate: 'advise', overridden_by: 'service',
          },
        },
        threshold: { min_labels: 10, min_precision_lower: 0.7, max_precision_upper: 0.5 },
        overrides: [{ rule: 'link.resolves', gate: 'advise' }],
      }
    );
    const anchor = rows.find((r) => r.rule === 'anchor.resolves');
    expect(anchor?.suggest?.gate).toBe('advise');
    const link = rows.find((r) => r.rule === 'link.resolves');
    expect([link?.gate, link?.overridden, link?.suggest]).toEqual(['advise', true, null]);
    // a rule whose findings are advice by context keeps their gate, not the registry's
    const reach = ruleRows(
      { findings: { total: 1, block: 0, advise: 1, by_rule: { 'document.reachable (advise)': 1 } } },
      { rules: { 'document.reachable': { real: 0, not: 1, unsure: 0, decided: 1, precision: 0, precision_lower_95: 0,
        may_block: false, gate: 'block' } }, threshold: { min_labels: 10, min_precision_lower: 0.7 } },
    );
    expect(reach[0].gate).toBe('advise');
  });
});
