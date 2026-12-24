/**
 * A provider's own mark, as its driver brings it (`ProviderDto.icon`, ADR-0079):
 * one SVG document drawn in `currentColor`. A kit keeps its provider's brand art
 * and the portal keys no glyph by a kit's provider id.
 *
 * Drawn as an image, never as markup: the URL goes into a CSS mask
 * (`--provider-icon`), so the mark takes the text's colour and nothing in the
 * document runs.
 */

/** The mark's `url(…)` for a CSS mask, or `null` when the driver brought none. */
export function providerIconUrl(icon: string | null | undefined): string | null {
  const svg = icon?.trim() ?? '';
  if (!svg.startsWith('<svg') || !svg.endsWith('</svg>')) return null;
  return `url("data:image/svg+xml,${encodeURIComponent(svg)}")`;
}
