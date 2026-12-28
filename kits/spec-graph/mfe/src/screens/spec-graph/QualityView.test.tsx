import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

// every call the test does not name waits forever (the findings graph below the table)
const { service } = vi.hoisted(() => ({
  service: new Proxy({} as Record<string, unknown>, {
    get: (o, k: string) => o[k] ?? (() => ({ fetch: () => new Promise(() => undefined) })),
  }),
}));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
}));

import type { Calibration, Metrics } from '../../api/types';
import { QualityView } from './QualityView';

const t = ((key: string) => key) as unknown as React.ComponentProps<typeof QualityView>['t'];
const rule = { real: 0, not: 9, unsure: 0, decided: 9, precision: 0, precision_lower_95: 0, may_block: false,
               gate: 'block' as const, suggest: { gate: 'advise' as const, why: 'labels say not' } };
const metrics: Metrics = { findings: { total: 2, block: 2, advise: 0, by_rule: { 'a.rule (block)': 1, 'b.rule (block)': 1 } } };
const calibration: Calibration = { rules: { 'a.rule': rule, 'b.rule': rule }, threshold: { min_labels: 10, min_precision_lower: 0.7 }, overrides: [] };

describe('QualityView', () => {
  it('a rule without a model blocks from the start, and the dismissed are counted apart', async () => {
    const at = { ...rule, gate: 'advise' as const, suggest: undefined };
    Object.assign(service, {
      metrics: () => ({ fetch: () => Promise.resolve({ answer: { findings: { ...metrics.findings, dismissed: 1 } } }) }),
      calibration: () => ({ fetch: () => Promise.resolve({ answer: { ...calibration, rules: { 'm.rule': at } } }) }),
    });
    render(<QualityView projectId="p1" t={t} />);
    const row = (await screen.findByText('a.rule')).closest('tr');
    expect(row?.textContent).toContain('quality_always');
    expect(screen.getByText('m.rule').closest('tr')?.textContent).toContain('quality_not_yet');
    expect(screen.getByText('quality_findings_split · dismissed_one')).toBeTruthy();
  });

  it('a second rule saved before the reload keeps the first one', async () => {
    let reads = 0;
    const set = vi.fn((..._a: unknown[]) => Promise.resolve({}));
    Object.assign(service, {
      metrics: () => ({ fetch: () => Promise.resolve({ answer: metrics }) }),
      // the first read answers; the reload after a save never does
      calibration: () => ({
        fetch: () => (reads++ === 0 ? Promise.resolve({ answer: calibration }) : new Promise(() => undefined)),
      }),
      setRules: () => ({ fetch: set }),
    });
    render(<QualityView projectId="p1" t={t} />);
    const [a, b] = await screen.findAllByText('quality_make_advice');
    await act(async () => fireEvent.click(a));
    await waitFor(() => expect(set).toHaveBeenCalledTimes(1));
    await act(async () => fireEvent.click(b));
    await waitFor(() => expect(set).toHaveBeenCalledTimes(2));
    expect(set.mock.calls[1][0]).toEqual({
      rules: [
        { rule: 'a.rule', gate: 'advise' },
        { rule: 'b.rule', gate: 'advise' },
      ],
    });
  });

  it('a failed save keeps the table, to choose again', async () => {
    Object.assign(service, {
      metrics: () => ({ fetch: () => Promise.resolve({ answer: metrics }) }),
      calibration: () => ({ fetch: () => Promise.resolve({ answer: calibration }) }),
      setRules: () => ({ fetch: () => Promise.reject(new Error('refused')) }),
    });
    render(<QualityView projectId="p1" t={t} />);
    fireEvent.click((await screen.findAllByText('quality_make_advice'))[0]);
    expect(await screen.findByText('refused')).toBeTruthy();
    expect(screen.getAllByText('quality_make_advice')).toHaveLength(2);
  });
});
