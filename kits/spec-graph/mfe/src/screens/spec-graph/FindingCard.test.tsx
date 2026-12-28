import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import type { Finding } from '../../api/types';
import { FindingRow } from './FindingCard';

const t = ((key: string) => key) as unknown as React.ComponentProps<typeof FindingRow>['t'];
const finding = {
  id: 'f1', rule: 'link.resolves', gate: 'block', title: 'A broken link', message: 'no such file',
  anchor: { line: 3 }, related: [],
} as unknown as Finding;

describe('FindingRow', () => {
  it('dismisses with a reason, and shows it with the way back once dismissed', async () => {
    const onDecide = vi.fn((..._a: unknown[]) => Promise.resolve());
    const row = (f: Finding) => <FindingRow path="docs/a.md" finding={f} t={t} onDecide={onDecide} onLabel={() => Promise.resolve()} />;
    const { rerender } = render(row(finding));
    fireEvent.click(screen.getByText('dismiss'));
    expect(onDecide).not.toHaveBeenCalled();
    fireEvent.change(screen.getByLabelText('dismiss_reason'), { target: { value: ' meant ' } });
    fireEvent.click(screen.getByText('dismiss'));
    await waitFor(() => expect(onDecide).toHaveBeenCalledWith(finding, 'dismissed', 'meant'));

    const gone: Finding = { ...finding, decision: { decision: 'dismissed', reason: 'meant', at: '2026-12-28T10:00:00Z', from: 'service' } };
    rerender(row(gone));
    expect(screen.getByText('2026-12-28 · meant')).toBeTruthy();
    expect(screen.queryByText('confirm')).toBeNull();
    fireEvent.click(screen.getByText('restore'));
    await waitFor(() => expect(onDecide).toHaveBeenLastCalledWith(gone, null, ''));
    // what the repository commits is not Studio's to take back
    rerender(row({ ...gone, decision: { decision: 'dismissed', reason: '', from: 'repository' } }));
    expect(screen.queryByText('restore')).toBeNull();
    expect(screen.getByText('decided_in_repository')).toBeTruthy();
  });

  it('says either side of a contradiction can change, and which is which', () => {
    const at = (line: number) => ({ section: null, line_start: line, line_end: line, quote: null });
    const two = { ...finding, rule: 'contradiction.value', anchor: at(3), related: [{ path: 'docs/PRD.md', anchor: at(9) }],
                  suggestion: { path: 'docs/a.md', line_start: 3, line_end: 3, text: '30 days' } } as Finding;
    const tell = ((k: string, p?: unknown) => (p ? `${k} ${JSON.stringify(p)}` : k)) as unknown as typeof t;
    const props = { t: tell, onDecide: () => Promise.resolve(), onLabel: () => Promise.resolve() };
    const { rerender } = render(<FindingRow path="docs/a.md" finding={two} {...props} />);
    expect(screen.getByText('suggestion_either {"here":"docs/a.md:3","other":"docs/PRD.md:9"}')).toBeTruthy();
    rerender(<FindingRow path="docs/a.md" finding={{ ...two, rule: 'link.resolves' }} {...props} />);
    expect(screen.getByText('suggestion')).toBeTruthy();
  });

  it('a decision that did not save says so and keeps its buttons', async () => {
    const onDecide = vi.fn(() => Promise.reject(new Error('refused')));
    render(
      <FindingRow path="docs/a.md" finding={finding} t={t} onDecide={onDecide}
                  onLabel={() => Promise.resolve()} onShow={() => undefined} />,
    );
    fireEvent.click(screen.getByText('confirm'));
    expect(await screen.findByText('refused')).toBeTruthy();
    expect(screen.queryByText('decided_confirmed')).toBeNull();
    expect((screen.getByText('confirm').closest('button') as HTMLButtonElement).disabled).toBe(false);
  });

  it('a label that did not save says so and keeps the form', async () => {
    render(
      <FindingRow path="docs/a.md" finding={finding} t={t} onDecide={() => Promise.resolve()}
                  onLabel={() => Promise.reject(new Error('label refused'))} onShow={() => undefined} />,
    );
    fireEvent.click(screen.getByText('label'));
    fireEvent.click(screen.getByText('label_save'));
    expect(await screen.findByText('label refused')).toBeTruthy();
    expect(screen.getByText('label_save')).toBeTruthy();
  });
});
