/**
 * The IDE's layout per edition, the ide kit's `editor.url`. Theia opens its
 * Glasshouse workbench when the page it loads carries
 * `?studioLayout=glasshouse` (kits/ide/theia/studio/src/common/studio-modes.ts,
 * `isGlasshouseLaunch`); on a Glasshouse installation the portal says so on
 * the session's address. It is only the default: the IDE
 * keeps a user's choice in Project › Workbench in its own storage and prefers
 * it over the parameter (browser/glasshouse-workbench.ts). The session gate
 * swaps `?token=` for a cookie and keeps the rest of the query.
 */

const LAYOUT_PARAM = 'studioLayout';
const GLASSHOUSE = 'glasshouse';

/** `url` with `studioLayout=glasshouse` on the Glasshouse edition; unchanged on any other. */
export function ideUrlFor(url: string, edition: string | undefined): string {
  if ((edition ?? '').trim().toLowerCase() !== GLASSHOUSE) return url;
  const hashAt = url.indexOf('#');
  const hash = hashAt >= 0 ? url.slice(hashAt) : '';
  const beforeHash = hashAt >= 0 ? url.slice(0, hashAt) : url;
  const queryAt = beforeHash.indexOf('?');
  const path = queryAt >= 0 ? beforeHash.slice(0, queryAt) : beforeHash;
  const query = queryAt >= 0 ? beforeHash.slice(queryAt + 1) : '';
  const params = new URLSearchParams(query);
  if (params.get(LAYOUT_PARAM) === GLASSHOUSE) return url;
  // Appended to the query as written, so the gate's token keeps its exact spelling.
  const kept = query
    .split('&')
    .filter((pair) => pair.length > 0 && pair.split('=')[0] !== LAYOUT_PARAM);
  kept.push(`${LAYOUT_PARAM}=${GLASSHOUSE}`);
  return `${path}?${kept.join('&')}${hash}`;
}
