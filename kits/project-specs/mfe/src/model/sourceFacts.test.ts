import { describe, expect, it, vi } from 'vitest';
import type { ProjectSource, ScreenText } from '@constructor-studio/mfe-shared';
import type { SpecsPerSourceListDto } from '@constructor-studio/project-specs-shared/documents/types';
import { specsColumn, type SpecsColumnInput } from './sourceFacts';

const t = Object.assign((key: string) => key, {
  count: (key: string, count: number) => `${key}:${count}`,
}) as unknown as ScreenText;

const source = (fullPath: string): ProjectSource => ({
  connection_id: 'c-1',
  full_path: fullPath,
  clone_url: `https://github.com/${fullPath}.git`,
});
const API = source('acme/api');
const WEB = source('acme/web');

const specs = (items: SpecsPerSourceListDto['items'], filesKnown = true): SpecsPerSourceListDto =>
  ({ items, files_known: filesKnown, total: items.length }) as SpecsPerSourceListDto;

const input = (over: Partial<SpecsColumnInput> = {}): SpecsColumnInput => ({
  t,
  sources: [API, WEB],
  specs: specs([{ repo: 'n-api', repo_full_path: 'Acme/API', specs: 23, history: 57, doc_files: 154 }]),
  uploads: [],
  openSource: null,
  openUploads: null,
  ...over,
});

describe("the Specs kit's column of the project's sources", () => {
  it("finds each source's count by its path, whatever its case, and says none for an unlisted one", () => {
    const column = specsColumn(input());
    expect(column.id).toBe('specs');
    expect(column.label).toBe('col_specs');
    expect(column.cells['acme/api']).toEqual({
      text: 'cell_specs:23',
      detail: 'cell_history:57 · cell_doc_files:154',
      value: 23,
    });
    expect(column.cells['acme/web']).toEqual({ text: 'cell_specs:0', detail: 'cell_doc_files:0', value: 0 });
    expect(column.summary).toBe('footer_specs:23');
  });

  it('says the bare number from a server that does not count doc files', () => {
    const column = specsColumn(input({ specs: specs([{ repo: 'n-api', repo_full_path: 'acme/api', specs: 4 }]) }));
    expect(column.cells['acme/api']).toEqual({ text: '4', value: 4 });
  });

  it('knows nothing, and sums nothing, when the files are not known or the read failed', () => {
    for (const unknown of [specs([], false), null]) {
      const column = specsColumn(input({ specs: unknown }));
      expect(column.cells).toEqual({});
      expect(column.summary).toBe('footer_specs_unknown');
    }
  });

  it('counts the uploaded documents among the specs, and cannot sum without them', () => {
    const uploads = [{ created_at: '2026-12-01T00:00:00Z' }, { created_at: '2026-12-03T00:00:00Z' }];
    expect(specsColumn(input({ uploads })).summary).toBe('footer_specs:25');
    expect(specsColumn(input({ uploads: null })).summary).toBe('footer_specs_unknown');
  });

  it('adds the uploaded files as a row of its own, dated by the newest, only when there are some', () => {
    const openUploads = vi.fn();
    const uploads = [{ created_at: '2026-12-01T00:00:00Z' }, { created_at: '2026-12-03T00:00:00Z' }];
    const [row] = specsColumn(input({ uploads, openUploads })).rows ?? [];
    expect(row).toMatchObject({
      id: 'uploads',
      name: 'uploads_name',
      note: 'uploads_note',
      lastAt: '2026-12-03T00:00:00Z',
      fact: { text: '2', value: 2 },
      open: { label: 'menu_open_uploads', run: openUploads },
    });
    expect(specsColumn(input({ uploads: [] })).rows).toEqual([]);
    expect(specsColumn(input({ uploads: null })).rows).toEqual([]);
    expect(specsColumn(input({ uploads })).rows?.[0].open).toBeNull();
  });

  it('opens what came out of a source only where something shows it', () => {
    const openSource = vi.fn();
    expect(specsColumn(input()).open).toBeNull();
    expect(specsColumn(input({ openSource })).open).toEqual({ label: 'menu_open_specs', source: openSource });
  });
});
