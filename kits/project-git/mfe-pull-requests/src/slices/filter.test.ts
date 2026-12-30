// @vitest-environment node
import { expect, it } from 'vitest';
import { chooseFilter, pullSlice } from './filter';
it('keeps the filter scoped to the project', () => {
  const state = pullSlice.reducer(undefined, chooseFilter({ project: 'demo', filter: 'merged' }));
  expect(state).toEqual({ project: 'demo', filter: 'merged' });
});
