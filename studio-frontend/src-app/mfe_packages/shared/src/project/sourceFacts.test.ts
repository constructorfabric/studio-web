import { act, renderHook } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';
import {
  publishSourceFacts,
  sourceFactsOf,
  usePublishSourceFacts,
  useSourceFacts,
  withdrawSourceFacts,
  type SourceFactColumn,
} from './sourceFacts';

const column = (id: string, order?: number): SourceFactColumn => ({
  id,
  label: id,
  order,
  cells: { 'acme/api': { text: `${id} of api`, value: 1 } },
});

afterEach(() => {
  for (const { id } of sourceFactsOf('p-1')) withdrawSourceFacts('p-1', id);
});

describe("a project's source facts", () => {
  it('lists the columns published for the project, in their order, and drops a withdrawn one', () => {
    publishSourceFacts('p-1', column('b', 20));
    publishSourceFacts('p-1', column('a', 10));
    publishSourceFacts('p-2', column('c'));
    expect(sourceFactsOf('p-1').map((c) => c.id)).toEqual(['a', 'b']);
    withdrawSourceFacts('p-1', 'a');
    expect(sourceFactsOf('p-1').map((c) => c.id)).toEqual(['b']);
    withdrawSourceFacts('p-2', 'c');
  });

  it('tells a reader in another realm, and keeps the same answer while nothing changed', () => {
    const reader = renderHook(() => useSourceFacts('p-1'));
    const empty = reader.result.current;
    expect(empty).toEqual([]);
    reader.rerender();
    expect(reader.result.current).toBe(empty);

    act(() => publishSourceFacts('p-1', column('a')));
    expect(reader.result.current.map((c) => c.id)).toEqual(['a']);
  });

  it('is published while the publisher is mounted, and withdrawn when it goes', () => {
    const published = column('a');
    const publisher = renderHook(() => usePublishSourceFacts('p-1', published));
    expect(sourceFactsOf('p-1')).toEqual([published]);
    publisher.unmount();
    expect(sourceFactsOf('p-1')).toEqual([]);
  });
});
