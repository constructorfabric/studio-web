/** Types of kits-layout.mjs, for the TypeScript that imports it. */
export interface MfePackage {
  /** Its folder's name under src-app/mfe_packages, or a kit MFE's package name without the scope. */
  name: string;
  /** Its folder, absolute. */
  dir: string;
  /** The kit's slug for a package in kits/<slug>/mfe, else null. */
  kit: string | null;
}
export function listMfePackages(frontendRoot: string): MfePackage[];
export function listKitManifests(frontendRoot: string): string[];
