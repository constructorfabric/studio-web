export const KIT_CATEGORIES = [
  'planning',
  'product',
  'delivery',
  'research',
  'reporting',
  'studio',
  'other',
] as const;

export type KitCategory = (typeof KIT_CATEGORIES)[number];

const catalogCategories = new Map<string, KitCategory>([
  ['project-lifecycle', 'planning'],
  ['project-specs', 'planning'],
  ['project-domain-model', 'planning'],
  // Extends Project model: the specifications as a graph, checked and judged.
  ['spec-graph', 'planning'],
  ['sdlc', 'planning'],
  // Glasshouse's project type: a fork of a vendor's code, built and deployed.
  ['vendor-code', 'product'],
  // A project's map from its own repositories (#1220): what the product is made of.
  ['dependency-map', 'product'],
  ['project-product', 'product'],
  ['components', 'product'],
  ['gears-project', 'product'],
  ['gears-matcher', 'product'],
  ['spec-mapping', 'product'],
  ['project-git', 'delivery'],
  ['project-tests', 'delivery'],
  ['delivery', 'delivery'],
  ['constructor-research', 'delivery'],
  ['compete', 'research'],
  ['mna', 'research'],
  ['org-costs', 'reporting'],
  ['org-reports', 'reporting'],
  // What moved in an organization's repositories, from Constructor Insight.
  ['insight', 'reporting'],
  ['assistant', 'studio'],
  ['studio-api-docs', 'studio'],
  ['ide', 'studio'],
]);

export function kitCategory(slug: string): KitCategory {
  return catalogCategories.get(slug) ?? 'other';
}
