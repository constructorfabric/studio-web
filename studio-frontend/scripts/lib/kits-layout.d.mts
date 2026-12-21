/** Types of kits-layout.mjs, for the TypeScript that imports it. */
export interface MfePackage {
  /** Its folder's name under src-app/mfe_packages, or a kit MFE's package name without the scope. */
  name: string;
  /** Its folder, absolute. */
  dir: string;
  /** The kit's slug for a package in kits/<slug>/mfe or kits/<slug>/mfe-<part>, else null. */
  kit: string | null;
}
/** A kit's MFE package folder: `mfe`, or `mfe-<part>` for a further one. */
export const KIT_MFE_DIR: RegExp;
export function listMfePackages(frontendRoot: string): MfePackage[];
/** A kit's library package folder: its part in the shell, or its shared code. */
export const KIT_LIBRARY_DIR: RegExp;
/** Every kit library package (`kits/<slug>/shell`, `kits/<slug>/shared`): a workspace, not an MFE. */
export function listKitLibraries(frontendRoot: string): MfePackage[];
export function listKitManifests(frontendRoot: string): string[];
