// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { ConnectionDto, RemoteRepoDto, Tenant } from '@constructor-studio/mfe-shared';
import type { VendorSnapshot } from '../api/types';
import {
  DEFAULT_OWNER,
  EMPTY_DRAFT,
  defaultLabel,
  defaultOwner,
  defaultTargetRepository,
  draftProblem,
  gitConnections,
  newestFirst,
  organizationChoices,
  publishBody,
  refOk,
  repositoryOk,
  repositoryUrl,
  statusVariant,
} from './snapshots';

const conn = (id: string, provider: string, label = id): ConnectionDto => ({
  id,
  owner_tenant_id: 'o',
  provider,
  label,
  account: 'bot',
  base_url: 'https://x',
  scope: 'organization',
  secret_ref: '',
  created_at_epoch_secs: 0,
});

const repo = (full_path: string): RemoteRepoDto => ({ id: full_path, name: full_path, full_path, clone_url: '' });

const tenant = (id: string, name: string): Tenant => ({
  id,
  name,
  status: 'active',
  self_managed: false,
  depth: 1,
  child_count: 0,
  created_at: '',
  updated_at: '',
});

describe('vendor snapshot rules', () => {
  it('offers only Git connections, by label', () => {
    const got = gitConnections([conn('s', 'slack'), conn('b', 'gitea', 'B'), conn('a', 'github', 'A'), conn('l', 'gitlab', 'C')]);
    expect(got.map((c) => c.id)).toEqual(['a', 'b', 'l']);
  });

  it('puts the company repository under the organization the connection already holds repositories in', () => {
    expect(defaultOwner([repo('bot/scratch'), repo('glasshouse-acme/a'), repo('glasshouse-acme/b'), repo('other/c')], 'bot')).toBe(
      'glasshouse-acme'
    );
    // Only the account's own repositories, or none: the default owner.
    expect(defaultOwner([repo('BOT/x')], 'bot')).toBe(DEFAULT_OWNER);
    expect(defaultOwner([], 'bot')).toBe(DEFAULT_OWNER);
    expect(defaultTargetRepository('acme', 'frontend/sub/learn')).toBe('acme/learn');
    expect(defaultTargetRepository('', 'partner/learn')).toBe('glasshouse/learn');
    expect(defaultTargetRepository('acme', '')).toBe('');
    expect(defaultLabel('partner/learn')).toBe('Learn');
  });

  it('checks repositories and refs as the backend does', () => {
    expect(repositoryOk('partner/learn')).toBe(true);
    expect(repositoryOk('g/a/b')).toBe(true);
    for (const bad of ['learn', 'a//b', 'a/../b', 'a/-b', 'a/b c']) expect(repositoryOk(bad)).toBe(false);
    expect(refOk('v1.4')).toBe(true);
    expect(refOk('release/2026-12')).toBe(true);
    for (const bad of ['', '-x', 'a..b', 'a b']) expect(refOk(bad)).toBe(false);
  });

  it('names the first thing a draft is missing, and sends each side in its own organization', () => {
    expect(draftProblem(EMPTY_DRAFT)).toBe('source_connection');
    const draft = {
      ...EMPTY_DRAFT,
      sourceConnectionId: 'gh',
      sourceRepository: 'partner/learn',
      gitRef: 'v1.4',
      targetOrgId: 'company',
      targetConnectionId: 'gitea',
      targetRepository: ' glasshouse/learn/ ',
      label: ' ',
      company: 'Constructor Labs',
    };
    expect(draftProblem({ ...draft, gitRef: 'a b' })).toBe('git_ref');
    expect(draftProblem({ ...draft, targetConnectionId: '' })).toBe('target_connection');
    expect(draftProblem(draft)).toBe(null);
    expect(publishBody(draft, 'vendor')).toEqual({
      source: { connection_id: 'gh', tenant: 'vendor', repository: 'partner/learn' },
      git_ref: 'v1.4',
      target: { connection_id: 'gitea', tenant: 'company', repository: 'glasshouse/learn' },
      company: 'Constructor Labs',
      private: true,
    });
  });

  it('lists each organization once, by name', () => {
    expect(
      organizationChoices([tenant('2', 'Zeta'), null, tenant('1', 'Alpha'), tenant('2', 'Zeta')]).map((t) => t.id)
    ).toEqual(['1', '2']);
  });

  it("links a repository on the provider's site, not its API host", () => {
    expect(repositoryUrl('https://api.github.com', 'acme/learn')).toBe('https://github.com/acme/learn');
    expect(repositoryUrl('https://git.example.org/', 'glasshouse/learn')).toBe('https://git.example.org/glasshouse/learn');
    expect(repositoryUrl('https://gitlab.example.org/api/v4', 'g/a/b')).toBe('https://gitlab.example.org/g/a/b');
    expect(repositoryUrl('', 'a/b')).toBe(null);
  });

  it('draws a status and orders the list newest first', () => {
    expect(statusVariant('succeeded')).toBe('success');
    expect(statusVariant('failed')).toBe('danger');
    expect(statusVariant('queued')).toBe('secondary');
    const at = (run_id: string, created_at: string) => ({ run_id, created_at }) as VendorSnapshot;
    expect(newestFirst([at('a', '2026-12-01T00:00:00Z'), at('b', '2026-12-02T00:00:00Z')]).map((s) => s.run_id)).toEqual([
      'b',
      'a',
    ]);
  });
});
