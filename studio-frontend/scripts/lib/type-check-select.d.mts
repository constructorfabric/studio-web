/** Types of type-check-select.mjs, for the TypeScript that imports it. */
export function selectOnly<P extends { name: string; packageName: string }>(projects: P[], only: string[]): P[];
