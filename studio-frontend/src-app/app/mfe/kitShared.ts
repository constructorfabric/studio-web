/**
 * Whether a runtime kit's bundle was built against the shared modules this
 * shell runs (#1155).
 *
 * A kit's bundle leaves React, the `@gears-frontx/*` runtime, react-query and
 * redux external (`kitSharedModules.json`): the shell provides its own at run
 * time, one instance of each. A bundle built against another major of one of
 * them (for 0.x, another minor) calls an API the shell's instance may not
 * have. `scripts/kit-pack.mjs` records what the bundle was built against,
 * `kit_shared: {module: version}`, in the packed `kit.json` and at the top of
 * the bundle's `mfe-manifest.json`, which `GET /studio-kits/v1/mfe-manifests`
 * hands over as the package's `config`. A listed package may also carry it
 * beside `config` (`KitMfeManifest.kit_shared`), which wins.
 *
 * A package that says nothing (packed before the field existed) is not
 * checked. Neither is a module the shell does not know a version of, nor a
 * version that does not read as semver.
 */

import type { KitMfeManifest } from '@/app/api/InstalledKitsApiService';

declare const __STUDIO_SHARED_VERSIONS__: Record<string, string> | undefined;

/** What this shell's build installed of each shared module (`vite.config.ts`); empty outside a Vite build. */
export const SHELL_SHARED_VERSIONS: Readonly<Record<string, string>> =
  typeof __STUDIO_SHARED_VERSIONS__ === 'undefined' ? {} : __STUDIO_SHARED_VERSIONS__;

type Json = Record<string, unknown>;

const isObject = (value: unknown): value is Json => typeof value === 'object' && value !== null && !Array.isArray(value);

/**
 * The line of compatible versions `version` is on: its major, or for 0.x
 * `0.<minor>`. Null when it does not read as `<major>.<minor>…`.
 */
export function compatibleLine(version: string): string | null {
  const found = /^\s*[=v^~]*(\d+)\.(\d+)/.exec(version);
  if (!found) return null;
  const major = Number(found[1]);
  return major === 0 ? `0.${Number(found[2])}` : String(major);
}

/** The `kit_shared` a listed package carries: beside its config, else inside it; null when neither. */
export function kitSharedOf(item: Pick<KitMfeManifest, 'config' | 'kit_shared'>): Record<string, string> | null {
  const raw = item.kit_shared ?? (isObject(item.config) ? item.config.kit_shared : undefined);
  if (!isObject(raw)) return null;
  const out: Record<string, string> = {};
  for (const [module, version] of Object.entries(raw)) {
    if (typeof version === 'string') out[module] = version;
  }
  return out;
}

/**
 * Each shared module the kit was built against at a line the shell does not
 * run, as `<module> <kit's> (this Studio runs <shell's>)`.
 */
export function sharedMismatches(
  kit: Readonly<Record<string, string>>,
  shell: Readonly<Record<string, string>>,
): string[] {
  const out: string[] = [];
  for (const [module, built] of Object.entries(kit)) {
    const runs = shell[module];
    if (runs === undefined) continue;
    const kitLine = compatibleLine(built);
    const shellLine = compatibleLine(runs);
    if (kitLine === null || shellLine === null || kitLine === shellLine) continue;
    out.push(`${module} ${built} (this Studio runs ${runs})`);
  }
  return out;
}

/** Throws why the package cannot share the shell's modules; nothing when it can or says nothing. */
export function checkKitShared(
  item: Pick<KitMfeManifest, 'config' | 'kit_shared'>,
  shell: Readonly<Record<string, string>>,
): void {
  const kit = kitSharedOf(item);
  if (!kit) return;
  const mismatches = sharedMismatches(kit, shell);
  if (mismatches.length === 0) return;
  throw new Error(
    `the kit was built against ${mismatches.join(', ')}; rebuild it with this Studio's kit SDK (kit-sdk.json)`,
  );
}
