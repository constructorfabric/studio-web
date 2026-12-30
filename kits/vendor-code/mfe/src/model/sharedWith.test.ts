// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { ProjectShare, SharePlan } from '../api/types';
import {
  companyShares,
  nameOk,
  planOptions,
  productRepositories,
  rowViews,
  shareProjectBody,
  shareRepositories,
  shareable,
} from './sharedWith';

const plan = (over: Partial<SharePlan> = {}): SharePlan => ({
  project_id: 'p1',
  company_organization_id: 'c1',
  company_name: 'Northwind',
  git_space_owner: 'northwind',
  rows: [
    { connection_id: 'gh', full_path: 'acme/web/shop', git_ref: 'develop', name: 'web-shop', target_repository: 'northwind/web-shop' },
    { connection_id: 'gh', full_path: 'acme/billing/core', git_ref: 'main', name: 'core', target_repository: 'northwind/core' },
  ],
  share_id: null,
  share_state: null,
  private: true,
  product_name: null,
  offered: ['specifications'],
  selected: [],
  ...over,
});

const share = (over: Partial<ProjectShare> = {}): ProjectShare => ({
  id: 's1',
  side: 'vendor',
  vendor_organization_id: 'v1',
  project_id: 'p1',
  company_organization_id: 'c1',
  company_name: 'Northwind',
  state: 'accepted',
  parts: [
    { kind: 'repository', repository: 'acme/web', git_ref: 'main', name: 'web' },
    { kind: 'repository', repository: 'acme/docs', git_ref: 'main', name: 'docs' },
    { kind: 'specifications' },
  ],
  invited_by: 'u1',
  invited_at: '2026-12-01T10:00:00Z',
  updated_at: '2026-12-02T10:00:00Z',
  whole_project: true,
  private: true,
  newest_version: {
    number: 2,
    state: 'failed',
    created_at: '2026-12-02T10:00:00Z',
    parts: [
      {
        kind: 'repository',
        state: 'copied',
        source_repository: 'acme/web',
        target_repository: 'northwind/web',
        commit: 'abc',
        branch: 'vendor',
      },
      { kind: 'specifications', state: 'copied' },
    ],
  },
  ...over,
});

describe('Shared with: a whole project', () => {
  it('keeps the repositories Sources attached through a connection, once each, in order', () => {
    const repos = productRepositories({
      sources: [
        { connection_id: 'gh', full_path: 'acme/web', clone_url: '' },
        { connection_id: '', full_path: 'acme/loose', clone_url: '' },
        { connection_id: 'gh', full_path: 'ACME/web/', clone_url: '' },
        { connection_id: 'gh', full_path: 'acme/api', clone_url: '' },
      ],
    });
    expect(repos.map((r) => r.full_path)).toEqual(['acme/web', 'acme/api']);
  });

  it('checks every row: a name is one segment, two rows never share one, a ref is a ref', () => {
    expect(nameOk('web-shop')).toBe(true);
    for (const bad of ['', 'a/b', '-x', '.x', 'a b']) expect(nameOk(bad)).toBe(false);
    const p = plan();
    expect(rowViews(p, {}).map((r) => [r.target, r.problem])).toEqual([
      ['northwind/web-shop', null],
      ['northwind/core', null],
    ]);
    const views = rowViews(p, { 'acme/billing/core': { name: 'WEB-SHOP' }, 'acme/web/shop': { gitRef: '-x' } });
    expect(views.map((r) => r.problem)).toEqual(['duplicate', 'duplicate']);
    expect(rowViews(p, { 'acme/web/shop': { gitRef: '-x' } })[0].problem).toBe('ref');
    expect(rowViews(p, { 'acme/web/shop': { name: 'a/b' } })[0].problem).toBe('name');
    expect(shareable(p, {})).toBe(true);
    expect(shareable(p, { 'acme/web/shop': { name: '' } })).toBe(false);
    // No Git space, no rows: nothing to share into or from.
    expect(shareable(plan({ git_space_owner: null }), {})).toBe(false);
    expect(shareable(plan({ rows: [] }), {})).toBe(false);
  });

  it('sends only the rows changed, the artifacts offered and the options', () => {
    const p = plan();
    expect(shareProjectBody(p, {}, planOptions(p))).toEqual({
      project_id: 'p1',
      company_organization_id: 'c1',
      artifacts: [],
      private: true,
    });
    const body = shareProjectBody(
      p,
      { 'acme/billing/core': { name: ' billing ' }, 'acme/web/shop': { gitRef: 'develop' } },
      { artifacts: ['specifications', 'dependency-map'], private: false, productName: ' Shop ' }
    );
    expect(body).toEqual({
      project_id: 'p1',
      company_organization_id: 'c1',
      repositories: [{ full_path: 'acme/billing/core', name: 'billing' }],
      // The map is not offered by this project: not sent.
      artifacts: ['specifications'],
      private: false,
      product_name: 'Shop',
    });
    // Shared again: the live share's options are where the dialog starts.
    expect(planOptions(plan({ share_id: 's1', private: false, product_name: 'Shop', selected: ['specifications'] }))).toEqual({
      artifacts: ['specifications'],
      private: false,
      productName: 'Shop',
    });
  });

  it("lists a company's repositories from its newest version, then those selected since", () => {
    const rows = shareRepositories(share());
    expect(rows).toEqual([
      { source: 'acme/web', target: 'northwind/web', state: 'copied', commit: 'abc', branch: 'vendor', error: null },
      { source: 'acme/docs', target: null, state: 'none', commit: null, branch: null, error: null },
    ]);
  });

  it('keeps one entry per company: its live share before an ended one', () => {
    const entries = companyShares([
      share({ id: 'old', state: 'revoked', invited_at: '2026-12-03T00:00:00Z' }),
      share({ id: 'live' }),
      share({ id: 'other', company_organization_id: 'c2', updated_at: '2026-12-05T00:00:00Z' }),
    ]);
    expect(entries.map((s) => s.id)).toEqual(['other', 'live']);
  });
});
