// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { productNameOf } from './env';

describe("the product's name", () => {
  it('is Glasshouse on that edition, whatever the case and spaces', () => {
    expect(productNameOf('glasshouse')).toBe('Glasshouse');
    expect(productNameOf(' GlassHouse ')).toBe('Glasshouse');
  });

  it('is Constructor Studio on studio, on an unknown edition and when none is said', () => {
    expect(productNameOf('studio')).toBe('Constructor Studio');
    expect(productNameOf('someday')).toBe('Constructor Studio');
    expect(productNameOf(undefined)).toBe('Constructor Studio');
  });
});
