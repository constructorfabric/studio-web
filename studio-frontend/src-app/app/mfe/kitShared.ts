/**
 * Whether a runtime kit's bundle was built against the shared modules this
 * shell runs (#1155).
 *
 * A kit's bundle leaves React, the `@gears-frontx/*` runtime, react-query and
 * redux external: the shell provides its own at run time, one instance of
 * each. Which modules, and the versions a bundle may be built against, is the
 * shared-dependency contract of the shell SDK
 * (`@constructor-studio/shell-sdk`, `SHARED_SINGLETONS`): a bundle built
 * outside a module's range calls an API the shell's instance may not have.
 * `scripts/kit-pack.mjs` records what the bundle was built against,
 * `kit_shared: {module: version}`, in the packed `kit.json` and at the top of
 * the bundle's `mfe-manifest.json`, which `GET /studio-kits/v1/mfe-manifests`
 * hands over as the package's `config`. A listed package may also carry it
 * beside `config` (`KitMfeManifest.kit_shared`), which wins.
 *
 * A package that says nothing (packed before the field existed) is not
 * checked. Neither is a module the contract does not list, nor a version that
 * does not read as semver.
 */

import { compatibleLine, parseVersion, SHARED_SINGLETONS, satisfies } from '@constructor-studio/shell-sdk';
import type { KitMfeManifest } from '@/app/api/InstalledKitsApiService';

declare const __STUDIO_SHARED_VERSIONS__: Record<string, string> | undefined;

/** What this shell's build installed of each shared module (`vite.config.ts`); empty outside a Vite build. */
export const SHELL_SHARED_VERSIONS: Readonly<Record<string, string>> =
  typeof __STUDIO_SHARED_VERSIONS__ === 'undefined' ? {} : __STUDIO_SHARED_VERSIONS__;

type Json = Record<string, unknown>;

const isObject = (value: unknown): value is Json => typeof value === 'object' && value !== null && !Array.isArray(value);

export { compatibleLine };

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
 * Each shared module the kit was built against outside the contract's range,
 * as `<module> <kit's> (this Studio takes <range>, runs <shell's>)`. A module
 * the contract does not list is held against the line the shell runs, if the
 * shell knows its version.
 */
export function sharedMismatches(
  kit: Readonly<Record<string, string>>,
  shell: Readonly<Record<string, string>>,
  contract: Readonly<Record<string, string>> = SHARED_SINGLETONS,
): string[] {
  const out: string[] = [];
  for (const [module, built] of Object.entries(kit)) {
    const runs = shell[module];
    const range = contract[module];
    if (range !== undefined) {
      if (parseVersion(built) === null || satisfies(built, range)) continue;
      out.push(`${module} ${built} (this Studio takes ${range}${runs === undefined ? '' : `, runs ${runs}`})`);
      continue;
    }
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
  contract: Readonly<Record<string, string>> = SHARED_SINGLETONS,
): void {
  const kit = kitSharedOf(item);
  if (!kit) return;
  const mismatches = sharedMismatches(kit, shell, contract);
  if (mismatches.length === 0) return;
  throw new Error(
    `the kit was built against ${mismatches.join(', ')}; rebuild it with this Studio's shell SDK (kit-sdk.json)`,
  );
}
