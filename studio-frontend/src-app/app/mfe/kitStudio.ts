/**
 * Whether a runtime kit's bundle is built for the Studio this shell is
 * (#1155, #1200).
 *
 * A kit's `kit.json` names the Studio versions it is built for, `studio`, a
 * semver range read as the backend reads it (`@constructor-studio/shell-sdk`,
 * `studioRangeAdmits`). The backend refuses a kit outside it at shelf add and
 * install, and an installed kit whose range no longer admits the running
 * Studio is listed with no config and the reason as its `error`, so the
 * shell shows a tile and never loads it. `scripts/kit-pack.mjs` also writes
 * the range at the top of each bundle's `mfe-manifest.json` (`kit_studio`),
 * which this holds against the Studio version the shell was built with: a
 * bundle the backend serves anyway (a local bundles directory) is refused
 * with the same tile.
 *
 * A package that names no range, or a shell that does not know its version
 * (built without `studio-backend/Cargo.toml` beside it), is not checked.
 */

import { studioRangeAdmits } from '@constructor-studio/shell-sdk';
import type { KitMfeManifest } from '@/app/api/InstalledKitsApiService';

declare const __STUDIO_VERSION__: string | undefined;

/** The Studio version this shell was built with (`vite.config.ts`); null outside a Vite build. */
export const SHELL_STUDIO_VERSION: string | null =
  typeof __STUDIO_VERSION__ === 'undefined' || !__STUDIO_VERSION__ ? null : __STUDIO_VERSION__;

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);

/** The `studio` range a listed package's bundle records (`kit_studio`); null when it records none. */
export function kitStudioOf(item: Pick<KitMfeManifest, 'config'>): string | null {
  const raw = isObject(item.config) ? item.config.kit_studio : undefined;
  return typeof raw === 'string' && raw.trim() !== '' ? raw : null;
}

/** Throws why the package is not built for Studio `version`; nothing when it is, or nothing says. */
export function checkKitStudio(
  item: Pick<KitMfeManifest, 'config' | 'kit_slug'>,
  version: string | null = SHELL_STUDIO_VERSION,
): void {
  const range = kitStudioOf(item);
  if (range === null || version === null) return;
  if (studioRangeAdmits(range, version)) return;
  throw new Error(
    `\`${item.kit_slug}\` is built for Studio ${range}, and this Studio is ${version}: install a version of the kit built for it`,
  );
}
