import { describe, expect, it } from 'vitest';
import { layoutOf, shownLayout } from './shellLayout';

describe('the layout the shell draws', () => {
  it('is the chosen one on a wide window', () => {
    expect(shownLayout('top', false)).toBe('top');
    expect(shownLayout('sidebar', false)).toBe('sidebar');
  });

  it('is the sidebar (a drawer) on a narrow window, whatever was chosen', () => {
    expect(shownLayout('top', true)).toBe('sidebar');
    expect(shownLayout('sidebar', true)).toBe('sidebar');
  });
});

describe('shell layout preference', () => {
  it('reads the sidebar only when it was chosen; anything else is the top bar', () => {
    expect(layoutOf('sidebar')).toBe('sidebar');
    expect(layoutOf('')).toBe('top');
    expect(layoutOf('top')).toBe('top');
    expect(layoutOf('rail')).toBe('top');
  });
});
