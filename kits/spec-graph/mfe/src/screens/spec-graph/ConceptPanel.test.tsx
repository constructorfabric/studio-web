// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { DocumentFindings, Facts, Finding, Stated } from '../../api/types';

const service: Record<string, unknown> = {};
vi.mock('@gears-frontx/react', async (original) => ({
  ...(await original<object>()),
  apiRegistry: { getService: () => service },
}));

import { ConceptPanel, StatedHere } from './ConceptPanel';

const t = ((k: string, p?: Record<string, unknown>) => (p ? `${k} ${JSON.stringify(p)}` : k)) as never;
const stated = (over: Partial<Stated>): Stated => ({
  key: 'fact:1', concept: 'concept:demo:page', subject: 'Page', aspect: 'max size', value: '500', status: 'active',
  quote: 'A page holds at most 500 items.', path: 'docs/DESIGN.md', line: 3, line_end: 3, section: 'sec:docs/DESIGN.md#pages', ...over,
});
const finding = (id: string, rule: string, line: number): Finding =>
  ({ id, rule, gate: 'advise', title: `${id} title`, anchor: { section: null, line_start: line, line_end: line, quote: null }, related: [] }) as unknown as Finding;
const read: Facts = {
  key: 'concept:demo:page',
  name: 'Page',
  facts: [stated({}), stated({ key: 'fact:2', path: 'docs/PRD.md', line: 9, line_end: 9, value: '200', status: 'deferred', section: null })],
  named_in: [{ key: 'sec:docs/DESIGN.md#pages', type: 'section', name: 'Pages', path: 'docs/DESIGN.md' }],
};

beforeEach(() => {
  service.facts = () => ({ fetch: () => Promise.resolve({ answer: read }) });
});
afterEach(cleanup);

describe('ConceptPanel', () => {
  it('lists what each document states, the contradictions there and the headings', async () => {
    const onPick = vi.fn();
    const stored: DocumentFindings[] = [
      { path: 'docs/PRD.md', findings: [finding('clash', 'contradiction.value', 9), finding('elsewhere', 'contradiction.value', 40), finding('link', 'link.resolves', 9)] },
    ] as unknown as DocumentFindings[];
    render(<ConceptPanel projectId="p" conceptKey="concept:demo:page" stored={stored} onPick={onPick} t={t} />);
    expect(await screen.findByText('concept_stated {"facts":2,"documents":2}')).toBeTruthy();
    expect(screen.getByText('fact_deferred')).toBeTruthy();
    // a broken link on the same line, or a contradiction of another passage, is not about it
    expect(screen.getByText('clash title')).toBeTruthy();
    expect(screen.queryByText('elsewhere title')).toBeNull();
    expect(screen.queryByText('link title')).toBeNull();
    const [first, second] = screen.getAllByTitle('fact_open_section');
    fireEvent.click(first);
    expect(onPick).toHaveBeenLastCalledWith('sec:docs/DESIGN.md#pages');
    fireEvent.click(second);
    expect(onPick).toHaveBeenLastCalledWith('doc:docs/PRD.md');
  });

  it('leads from what a section states to what it is about', async () => {
    const onPick = vi.fn();
    render(<StatedHere projectId="p" sectionKey="sec:docs/DESIGN.md#pages" onPick={onPick} t={t} />);
    fireEvent.click((await screen.findAllByTitle('fact_open_concept'))[0]);
    expect(onPick).toHaveBeenCalledWith('concept:demo:page');
  });
});
