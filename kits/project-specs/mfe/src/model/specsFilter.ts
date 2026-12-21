/** The values of the Specs list's *Filter specs*, in the menu's order */

// @cpt-dod:cpt-studiofrontend-dod-project-specs-filter-state:p1
export const SPECS_FILTERS = [
  'all',
  'with_findings',
  'failing',
  'check_needed',
  'type_not_set',
  'type_to_confirm',
  'type_confirmed',
  'not_specifications',
] as const;

export type SpecsFilter = (typeof SPECS_FILTERS)[number];

export const isSpecsFilter = (value: unknown): value is SpecsFilter =>
  SPECS_FILTERS.includes(value as SpecsFilter);

/** What the list opens on: its search, its filter and its document type. */
export interface SpecsFilterSeed {
  search: string;
  filter: SpecsFilter;
  documentType: string | null;
}

/** "Show this source's specs" (Sources' row menu): its path searched, confirmed types only. */
export function sourceSpecsFilter(source: string): SpecsFilterSeed {
  return { search: source, filter: 'type_confirmed', documentType: null };
}
