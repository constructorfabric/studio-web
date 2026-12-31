// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { documentsOf, folderOf, invalid, labelOf, needsName, scopeOf } from './scope';

describe('the documents a graph reads', () => {
  it('turns folders into roots under one name, and parts with their own docs into their paths', () => {
    expect(scopeOf({ folders: ['docs'], name: 'My Shop' })).toBe('--docs-root docs --name my-shop');
    expect(scopeOf({ folders: ['docs', 'gears/a/docs', 'architecture'], name: 'shop', trace: 'mixed' })).toBe(
      '--trace mixed --docs-root docs --docs-root architecture --name shop gears/a',
    );
    expect(scopeOf({ folders: ['gears/a/docs', 'gears/b/docs'], name: '', trace: 'auto' })).toBe('gears/a gears/b');
  });

  it('says what is missing', () => {
    expect(invalid({ folders: [], name: 'x' })).toBe('setup_need_folder');
    expect(invalid({ folders: ['docs'], name: '***' })).toBe('setup_need_name');
    expect(invalid({ folders: ['docs'], name: 'shop' })).toBeNull();
    // the parts are named by their paths
    expect(invalid({ folders: ['gears/a/docs'], name: '' })).toBeNull();
    expect(needsName({ folders: ['gears/a/docs', 'docs'], name: '' })).toBe(true);
    expect(labelOf('  Shop  Front ')).toBe('shop-front');
    expect(['./docs/', '/a/b', '.', ' '].map(folderOf)).toEqual(['docs', 'a/b', '', '']);
  });

  it('reads a scope string back', () => {
    // as it used to end
    expect(documentsOf('--docs-root docs --name shop .')).toEqual({ folders: ['docs'], name: 'shop', trace: 'auto' });
    const mixed = '--trace none --docs-root docs --docs-root specs --name shop gears/a gears/b';
    expect(documentsOf(mixed)).toEqual({
      folders: ['docs', 'specs', 'gears/a/docs', 'gears/b/docs'],
      name: 'shop',
      trace: 'none',
    });
    expect(scopeOf(documentsOf(mixed))).toBe(mixed);
    expect(documentsOf('--trace sometimes gears/a').trace).toBe('auto');
    expect(documentsOf(undefined).folders).toEqual([]);
  });
});
