/** `kit.json`'s `studio` range, read as the backend reads it (studio-range.js). */

export interface StudioComparator {
  op: string;
  major: number | null;
  minor: number | null;
  patch: number | null;
  pre: (string | number)[];
}

export declare function parseStudioRange(range: string): StudioComparator[] | null;
export declare function studioRangeAdmits(range: string | null | undefined, version: string): boolean;
export declare function defaultStudioRange(version: string): string;
