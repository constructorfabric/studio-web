import { describe, expect, it } from 'vitest';
import type { ProjectSource } from '@constructor-studio/mfe-shared';
import type { VendorSnapshot } from '../api/types';
import { defaultRefOf, isProductSnapshot, productRepositories, shareRef, sharedCompanies } from './sharedWith';
import { publishBody, EMPTY_DRAFT } from './snapshots';

const repo = (full_path: string, connection_id = 'gh', branch?: string): ProjectSource => ({
  connection_id,
  full_path,
  clone_url: `https://github.com/${full_path}.git`,
  ...(branch ? { branch } : {}),
});

const snapshot = (over: Partial<VendorSnapshot>): VendorSnapshot => ({
  run_id: 'r',
  status: 'succeeded',
  source_connection_id: 'gh',
  source_repository: 'frontend/learn',
  git_ref: 'main',
  target_tenant: 'acme',
  target_connection_id: 'gitea',
  target_repository: 'glasshouse/learn',
  label: 'Learn',
  private: true,
  requested_by: 'me',
  created_at: '2026-12-01T10:00:00Z',
  ...over,
});

describe("a Vendor product's repositories", () => {
  it('are the Sources with a connection and a path, each once', () => {
    expect(
      productRepositories({
        sources: [repo('frontend/learn'), repo('Frontend/Learn/'), repo('backend/learn-api'), { ...repo('x/y'), connection_id: '' }],
      }).map((r) => r.full_path)
    ).toEqual(['frontend/learn', 'backend/learn-api']);
    expect(productRepositories(null)).toEqual([]);
  });

  it('are shared at the default ref, else their branch, else main', () => {
    expect(shareRef(repo('a/b', 'gh', 'develop'), 'v1.4')).toBe('v1.4');
    expect(shareRef(repo('a/b', 'gh', 'develop'), '  ')).toBe('develop');
    expect(shareRef(repo('a/b'))).toBe('main');
    expect(defaultRefOf({ value: { default_ref: ' v2 ' } })).toBe('v2');
    expect(defaultRefOf({ value: {} })).toBeNull();
    expect(defaultRefOf(undefined)).toBeNull();
  });
});

describe("a Vendor product's snapshots", () => {
  const repos = [repo('frontend/learn')];

  it('are those naming the project, or naming none from one of its repositories through the same connection', () => {
    expect(isProductSnapshot(snapshot({ project_id: 'p1', source_repository: 'other/repo' }), 'p1', repos)).toBe(true);
    expect(isProductSnapshot(snapshot({ project_id: 'p2' }), 'p1', repos)).toBe(false);
    expect(isProductSnapshot(snapshot({}), 'p1', repos)).toBe(true);
    expect(isProductSnapshot(snapshot({ source_connection_id: 'gl' }), 'p1', repos)).toBe(false);
    expect(isProductSnapshot(snapshot({ source_repository: 'frontend/other' }), 'p1', repos)).toBe(false);
  });

  it('group by company repository, newest first, with the newest delivered one', () => {
    const rows = sharedCompanies(
      [
        snapshot({ run_id: 'a1', created_at: '2026-12-01T10:00:00Z', commit: 'c1' }),
        snapshot({ run_id: 'a2', created_at: '2026-12-03T10:00:00Z', status: 'failed', commit: null }),
        snapshot({ run_id: 'b1', target_tenant: 'globex', target_repository: 'glasshouse/learn', created_at: '2026-12-02T10:00:00Z', commit: 'c2' }),
        snapshot({ run_id: 'x', project_id: 'other' }),
      ],
      'p1',
      repos
    );
    expect(rows.map((r) => [r.targetTenant, r.latest.run_id, r.delivered?.run_id, r.count])).toEqual([
      ['acme', 'a2', 'a1', 2],
      ['globex', 'b1', 'b1', 1],
    ]);
  });

  it('are published with the project recorded', () => {
    const draft = {
      ...EMPTY_DRAFT,
      sourceConnectionId: 'gh',
      sourceRepository: 'frontend/learn',
      gitRef: 'main',
      targetOrgId: 'acme',
      targetConnectionId: 'gitea',
      targetRepository: 'glasshouse/learn',
    };
    expect(publishBody(draft, 'vendor', 'p1').project_id).toBe('p1');
    expect('project_id' in publishBody(draft, 'vendor')).toBe(false);
  });
});
