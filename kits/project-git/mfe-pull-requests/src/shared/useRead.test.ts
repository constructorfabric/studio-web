import { renderHook, waitFor } from '@testing-library/react';
import { it, expect } from 'vitest';
import { useRead } from './useRead';

it('does not show the previous project while a new one loads', async () => {
  const first = async () => 1;
  const next = async () => 2;
  const { result, rerender } = renderHook((load) => useRead(load), { initialProps: first });
  await waitFor(() => expect(result.current.data).toBe(1));
  rerender(next);
  expect(result.current.data).toBeUndefined();
  await waitFor(() => expect(result.current.data).toBe(2));
});
