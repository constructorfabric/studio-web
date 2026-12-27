/**
 * The Specs kit's column in another kit's list of the project's sources
 * (`SourceFactColumn`, mfe-shared): how many specs came out of each source,
 * of how many doc files, with the history apart; their sum in the list's
 * footer; and the files uploaded to the project as a row of their own. Keyed
 * by the source's path (`repo_full_path` of `specs-per-source`), so the list
 * needs nothing of the artifact graph.
 */

import type { ProjectSource, ScreenText, SourceFact, SourceFactColumn } from '@constructor-studio/mfe-shared';
import type { DocumentDto, SpecsPerSourceListDto } from '@constructor-studio/project-specs-shared/documents/types';

export const SPECS_COLUMN_ID = 'specs';

export interface SpecsColumnInput {
  t: ScreenText;
  /** The project's sources, as its config lists them. */
  sources: readonly ProjectSource[];
  /** `null` when they could not be read. */
  specs: SpecsPerSourceListDto | null;
  /** The project's own documents; `null` when they could not be read. */
  uploads: readonly Pick<DocumentDto, 'created_at'>[] | null;
  /** Opens what came out of a source; null where no tab shows it. */
  openSource: ((fullPath: string) => void) | null;
  /** Opens the uploaded documents; null where no tab lists them. */
  openUploads: (() => void) | null;
}

function pathKey(path: string): string {
  return path.trim().toLowerCase();
}

function newest(uploads: readonly Pick<DocumentDto, 'created_at'>[]): string | null {
  return uploads.reduce<string | null>(
    (latest, document) =>
      latest === null || Date.parse(document.created_at) > Date.parse(latest) ? document.created_at : latest,
    null
  );
}

/**
 * A source's specs: "23 specs · 154 doc files" where the doc files are
 * counted, with "57 history" between where there is some; the bare number
 * from a server that does not count doc files.
 */
function factOf(t: ScreenText, specs: number, docFiles: number | null, history: number): SourceFact {
  if (docFiles === null) return { text: String(specs), value: specs };
  const detail = [...(history > 0 ? [t.count('cell_history', history)] : []), t.count('cell_doc_files', docFiles)];
  return { text: t.count('cell_specs', specs), detail: detail.join(' · '), value: specs };
}

export function specsColumn({ t, sources, specs, uploads, openSource, openUploads }: SpecsColumnInput): SourceFactColumn {
  const known = specs?.files_known === true;
  const byPath = new Map(
    (specs?.items ?? []).filter((item) => item.repo_full_path).map((item) => [pathKey(item.repo_full_path ?? ''), item])
  );
  const cells: Record<string, SourceFact> = {};
  let sum = 0;
  if (known) {
    for (const source of sources) {
      const item = byPath.get(pathKey(source.full_path));
      // Unlisted is none of either; a listed repository without the field is a server that does not count them.
      const docFiles = item ? (item.doc_files ?? null) : 0;
      cells[source.full_path] = factOf(t, item?.specs ?? 0, docFiles, item?.history ?? 0);
      sum += item?.specs ?? 0;
    }
  }
  // The uploaded documents count among the specs: unread, the sum would be short.
  const total = known && uploads !== null ? sum + uploads.length : null;
  return {
    id: SPECS_COLUMN_ID,
    label: t('col_specs'),
    order: 10,
    width: '12rem',
    cells,
    summary: total === null ? t('footer_specs_unknown') : t.count('footer_specs', total),
    open: openSource && { label: t('menu_open_specs'), source: openSource },
    rows:
      uploads && uploads.length > 0
        ? [
            {
              id: 'uploads',
              name: t('uploads_name'),
              note: t('uploads_note'),
              lastAt: newest(uploads),
              fact: { text: String(uploads.length), value: uploads.length },
              open: openUploads && { label: t('menu_open_uploads'), run: openUploads },
            },
          ]
        : [],
  };
}
