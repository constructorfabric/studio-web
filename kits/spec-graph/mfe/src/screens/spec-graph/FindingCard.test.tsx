import { fireEvent, render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';
import type { Finding } from '../../api/types';
import { FindingRow } from './FindingCard';

const t = ((key: string) => key) as unknown as React.ComponentProps<typeof FindingRow>['t'];
const finding = {
  id: 'f1', rule: 'link.resolves', gate: 'block', title: 'A broken link', message: 'no such file',
  anchor: { line: 3 }, related: [],
} as unknown as Finding;

describe('FindingRow', () => {
  it('a decision that did not save says so and keeps its buttons', async () => {
    const onDecide = vi.fn(() => Promise.reject(new Error('refused')));
    render(
      <FindingRow path="docs/a.md" finding={finding} graphBuilt={false} t={t} onDecide={onDecide}
                  onLabel={() => Promise.resolve()} onShow={() => undefined} />,
    );
    fireEvent.click(screen.getByText('confirm'));
    expect(await screen.findByText('refused')).toBeTruthy();
    expect(screen.queryByText('decided_confirmed')).toBeNull();
    expect((screen.getByText('confirm').closest('button') as HTMLButtonElement).disabled).toBe(false);
  });

  it('a label that did not save says so and keeps the form', async () => {
    render(
      <FindingRow path="docs/a.md" finding={finding} graphBuilt={false} t={t} onDecide={() => Promise.resolve()}
                  onLabel={() => Promise.reject(new Error('label refused'))} onShow={() => undefined} />,
    );
    fireEvent.click(screen.getByText('label'));
    fireEvent.click(screen.getByText('label_save'));
    expect(await screen.findByText('label refused')).toBeTruthy();
    expect(screen.getByText('label_save')).toBeTruthy();
  });
});
