/**
 * The kit library's sections, in the order it shows them. A kit files itself
 * under one in its manifest (`kit.json` `category`, which the catalogue
 * answers as `CatalogKit.category`), so the library names no kit; a kit that
 * names none, or one this portal does not know, is shown under `other`.
 */
export const KIT_CATEGORIES = [
  'planning',
  'product',
  'delivery',
  'research',
  'reporting',
  'solutions',
  'platform',
  'studio',
  'other',
] as const;

export type KitCategory = (typeof KIT_CATEGORIES)[number];

const isCategory = (value: string): value is KitCategory => (KIT_CATEGORIES as readonly string[]).includes(value);

/** The section a kit is shown under: the one its manifest names, else `other`. */
export function kitCategory(kit: { category?: string | null }): KitCategory {
  const named = kit.category ?? null;
  return named !== null && isCategory(named) ? named : 'other';
}
