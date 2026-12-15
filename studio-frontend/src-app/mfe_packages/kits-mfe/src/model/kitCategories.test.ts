import { describe, expect, it } from 'vitest';
import { KIT_CATEGORIES, kitCategory } from './kitCategories';

describe('kitCategory', () => {
  it('files the Glasshouse kits under their own categories, not other', () => {
    expect(kitCategory('spec-graph')).toBe('planning');
    expect(kitCategory('vendor-code')).toBe('product');
    expect(kitCategory('dependency-map')).toBe('product');
  });

  it('keeps an unknown kit in other', () => {
    expect(kitCategory('someone-elses-kit')).toBe('other');
    expect(KIT_CATEGORIES).toContain('other');
  });
});
