/** The shared-dependency contract between the shell and a kit's MFE (contract.js). */

export interface Version {
  major: number;
  minor: number;
  patch: number;
  pre: (string | number)[];
}

export interface Comparator {
  op: '>=' | '<=' | '>' | '<' | '=';
  version: Version;
}

export interface SharedMismatch {
  module: string;
  version: string;
  range: string;
}

export declare const CONTRACT_VERSION: number;
export declare const SHARED_SINGLETONS: Readonly<Record<string, string>>;
export declare const SHARED_MODULES: readonly string[];
export declare function parseVersion(text: string): Version | null;
export declare function compareVersions(a: Version, b: Version): number;
export declare function parseRange(range: string): Comparator[][] | null;
export declare function satisfies(version: string, range: string): boolean;
export declare function compatibleLine(version: string): string | null;
export declare function sharedMismatches(
  builtAgainst: Readonly<Record<string, string>>,
  contract?: Readonly<Record<string, string>>,
): SharedMismatch[];
