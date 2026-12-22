/** Types of kits-layout.mjs, for the TypeScript that imports it. */
export interface MfePackage {
  /** Its folder's name under src-app/mfe_packages, or a kit package's name without the scope. */
  name: string;
  /** Its folder, absolute. */
  dir: string;
  /** The kit's slug for a package in its kit's folder (kits/<slug>/mfe, mfe-<part>, shell, shared), else null. */
  kit: string | null;
}
/** A kit's MFE package folders, as package.json's `workspaces` names them under `../kits/*\/`: `mfe`, `mfe-*`. */
export const KIT_MFE_FOLDERS: readonly string[];
/** A kit's library package folders, the same way: `shell`, `shared`. */
export const KIT_LIBRARY_FOLDERS: readonly string[];
/** A kit's MFE package folder: `mfe`, or `mfe-<part>` for a further one (`KIT_MFE_FOLDERS`). */
export const KIT_MFE_DIR: RegExp;
export function listMfePackages(frontendRoot: string): MfePackage[];
/** A kit's library package folder: its part in the shell, or its shared code (`KIT_LIBRARY_FOLDERS`). */
export const KIT_LIBRARY_DIR: RegExp;
/** Every kit library package (`kits/<slug>/shell`, `kits/<slug>/shared`): a workspace, not an MFE. */
export function listKitLibraries(frontendRoot: string): MfePackage[];
export function listKitManifests(frontendRoot: string): string[];
