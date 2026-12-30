// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { KIT_CATEGORIES, kitCategory } from './kitCategories';

describe('kitCategory', () => {
  it('files a kit under the category its manifest names', () => {
    expect(kitCategory({ category: 'planning' })).toBe('planning');
    expect(kitCategory({ category: 'reporting' })).toBe('reporting');
  });

  it('keeps a kit that names none, or one this portal does not know, in other', () => {
    expect(kitCategory({})).toBe('other');
    expect(kitCategory({ category: null })).toBe('other');
    expect(kitCategory({ category: 'gardening' })).toBe('other');
    expect(KIT_CATEGORIES).toContain('other');
  });
});
