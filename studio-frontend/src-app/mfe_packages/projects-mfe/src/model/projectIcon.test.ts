// @vitest-environment node
import { describe, expect, it } from 'vitest';
import { DEFAULT_PROJECT_ICON, PROJECT_COLORS, PROJECT_GLYPHS, projectIcon } from './projectIcon';

describe('projectIcon', () => {
  it('reads a glyph and a colour this portal draws', () => {
    expect(projectIcon('rocket', 'blue')).toEqual({ glyph: 'rocket', color: 'blue' });
  });

  it('is null for a missing half or a name it cannot draw', () => {
    expect(projectIcon(null, 'blue')).toBeNull();
    expect(projectIcon('rocket', undefined)).toBeNull();
    expect(projectIcon('unicorn', 'blue')).toBeNull();
    expect(projectIcon('rocket', '#ff0000')).toBeNull();
  });

  it('has a default out of its own lists', () => {
    expect(PROJECT_GLYPHS).toContain(DEFAULT_PROJECT_ICON.glyph);
    expect(PROJECT_COLORS).toContain(DEFAULT_PROJECT_ICON.color);
  });
});
