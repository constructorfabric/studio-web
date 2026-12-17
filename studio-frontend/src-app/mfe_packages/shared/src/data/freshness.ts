/**
 * How long a heavy read shared by several screens answers them again: the
 * project domain model, its glossary and the build estimate, read by the
 * Project domain model screen and the Issues screen alike, and a level's
 * settings document, read by the top bar, the sidebar and the bar over the
 * screen. A read within this long of the last answer shares it (and a read in
 * flight is joined), unless the caller asks `fresh`: after a write, or once a
 * build has ended.
 */
export const SHARED_FRESH_MS = 15_000;

const FRESH = { staleTime: 0 } as const;
const SHARED = { staleTime: SHARED_FRESH_MS } as const;

/** The fetch options of a shared read: `fresh` asks the server again. */
export const freshness = (fresh?: boolean): { staleTime: number } => (fresh ? FRESH : SHARED);
