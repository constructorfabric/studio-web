/**
 * A project's icon: one glyph and one colour, both names the server lists
 * (`project_settings` `glyphs`, `colors`; studio-backend
 * `organizations/project_settings.rs`). Names only: how each is drawn is
 * `components/ProjectIcon.tsx`'s.
 */

/** The glyphs and colours as the server listed them when this was written; its answer wins. */
export const PROJECT_GLYPHS = [
  'folder',
  'box',
  'rocket',
  'code',
  'database',
  'globe',
  'layers',
  'flask',
  'book',
  'shield',
  'cpu',
  'briefcase',
] as const;
export const PROJECT_COLORS = ['neutral', 'primary', 'blue', 'green', 'amber', 'red'] as const;

export type ProjectGlyph = (typeof PROJECT_GLYPHS)[number];
export type ProjectColor = (typeof PROJECT_COLORS)[number];

export interface ProjectIconChoice {
  glyph: ProjectGlyph;
  color: ProjectColor;
}

/** The icon a project is drawn with when none was chosen. */
export const DEFAULT_PROJECT_ICON: ProjectIconChoice = { glyph: 'folder', color: 'neutral' };

const isGlyph = (value: unknown): value is ProjectGlyph =>
  typeof value === 'string' && (PROJECT_GLYPHS as readonly string[]).includes(value);
const isColor = (value: unknown): value is ProjectColor =>
  typeof value === 'string' && (PROJECT_COLORS as readonly string[]).includes(value);

/**
 * The icon a glyph and a colour name, or `null` when either is missing or one
 * this portal cannot draw (a newer server's): the caller then draws its default.
 */
export function projectIcon(glyph: string | null | undefined, color: string | null | undefined): ProjectIconChoice | null {
  return isGlyph(glyph) && isColor(color) ? { glyph, color } : null;
}
