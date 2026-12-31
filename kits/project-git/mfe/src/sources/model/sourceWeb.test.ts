// @vitest-environment node
import { describe, expect, it } from 'vitest';
import {
  providerSiteUrl,
  repositoryWebUrl,
  sourceWebUrls,
  supportsPullRequests,
  type SourceWebInput,
} from './sourceWeb';

describe('repositoryWebUrl', () => {
  it.each([
    ['https://github.com/acme/api.git', 'https://github.com/acme/api'],
    ['https://jdoe@bitbucket.org/acme/api.git', 'https://bitbucket.org/acme/api'],
    ['https://x-access-token:secret@github.com/acme/api.git', 'https://github.com/acme/api'],
    ['http://git.internal:8443/acme/api.git', 'http://git.internal:8443/acme/api'],
    ['https://gitlab.com/group/sub/api/', 'https://gitlab.com/group/sub/api'],
    ['https://github.com/acme/api.github.io.git', 'https://github.com/acme/api.github.io'],
  ])('%s opens %s', (cloneUrl, page) => {
    expect(repositoryWebUrl(cloneUrl)).toBe(page);
  });

  it.each([
    'git@github.com:acme/api.git',
    'ssh://git@github.com/acme/api.git',
    'git://github.com/acme/api.git',
    'https://github.com/',
    '',
  ])('%s gives none', (cloneUrl) => {
    expect(repositoryWebUrl(cloneUrl)).toBeNull();
  });
});

describe('providerSiteUrl', () => {
  it.each([
    ['https://api.github.com', 'https://github.com'],
    ['https://api.github.com/', 'https://github.com'],
    ['https://ghe.example.com/api/v3', 'https://ghe.example.com'],
    ['https://gitlab.example.com/api/v4/', 'https://gitlab.example.com'],
    ['https://gitlab.example.com', 'https://gitlab.example.com'],
    ['https://example.com/gitlab/api/v4', 'https://example.com/gitlab'],
    ['https://api.bitbucket.org/2.0', 'https://bitbucket.org'],
  ])('%s is the site %s', (base, site) => {
    expect(providerSiteUrl(base)).toBe(site);
  });

  it.each([null, '', 'not a url', 'ssh://git.example.com'])('%s names no site', (base) => {
    expect(providerSiteUrl(base)).toBeNull();
  });
});

describe('sourceWebUrls', () => {
  const source = (overrides: Partial<SourceWebInput> = {}): SourceWebInput => ({
    provider: 'github',
    cloneUrl: 'https://github.com/acme/api.git',
    baseUrl: null,
    fullPath: 'acme/api',
    branch: 'main',
    ...overrides,
  });

  it('opens a GitHub repository and its branch', () => {
    expect(sourceWebUrls(source())).toEqual({
      repository: 'https://github.com/acme/api',
      branch: 'https://github.com/acme/api/tree/main',
    });
  });

  it('opens a GitLab repository and its branch under /-/tree', () => {
    expect(
      sourceWebUrls(
        source({
          provider: 'gitlab',
          cloneUrl: 'https://gitlab.example.com/acme/platform/api.git',
          fullPath: 'acme/platform/api',
        })
      )
    ).toEqual({
      repository: 'https://gitlab.example.com/acme/platform/api',
      branch: 'https://gitlab.example.com/acme/platform/api/-/tree/main',
    });
  });

  it('opens a Gitea repository and its branch under /src/branch', () => {
    expect(
      sourceWebUrls(
        source({
          provider: 'gitea',
          cloneUrl: 'http://glasshouse-gitea:3000/glasshouse/learn.git',
          fullPath: 'glasshouse/learn',
        })
      )
    ).toEqual({
      repository: 'http://glasshouse-gitea:3000/glasshouse/learn',
      branch: 'http://glasshouse-gitea:3000/glasshouse/learn/src/branch/main',
    });
  });

  it('builds a self-hosted repository from the connection base when the clone URL is SSH', () => {
    expect(
      sourceWebUrls(
        source({
          provider: 'gitlab',
          cloneUrl: 'git@gitlab.example.com:acme/platform/api.git',
          baseUrl: 'https://gitlab.example.com',
          fullPath: 'acme/platform/api',
        })
      )?.repository
    ).toBe('https://gitlab.example.com/acme/platform/api');
  });

  it('strips an API path from the connection base', () => {
    expect(
      sourceWebUrls(
        source({ cloneUrl: 'git@ghe.example.com:acme/api.git', baseUrl: 'https://ghe.example.com/api/v3' })
      )
    ).toEqual({
      repository: 'https://ghe.example.com/acme/api',
      branch: 'https://ghe.example.com/acme/api/tree/main',
    });
    expect(
      sourceWebUrls(
        source({ provider: 'gitlab', cloneUrl: 'ssh://git@gl/acme/api.git', baseUrl: 'https://gl.example/api/v4' })
      )?.branch
    ).toBe('https://gl.example/acme/api/-/tree/main');
  });

  it('keeps the slashes of a branch and escapes the rest', () => {
    expect(sourceWebUrls(source({ branch: 'feature/a#b' }))?.branch).toBe(
      'https://github.com/acme/api/tree/feature/a%23b'
    );
  });

  it('has no branch page without a branch or for an unknown provider', () => {
    expect(sourceWebUrls(source({ branch: null }))?.branch).toBeNull();
    expect(sourceWebUrls(source({ provider: 'azure' }))).toEqual({
      repository: 'https://github.com/acme/api',
      branch: null,
    });
  });

  it('is none when neither the clone URL nor a base says where', () => {
    expect(sourceWebUrls(source({ cloneUrl: 'git@github.com:acme/api.git' }))).toBeNull();
  });
});

describe('supportsPullRequests', () => {
  it('is GitHub only', () => {
    expect(supportsPullRequests('github')).toBe(true);
    expect(supportsPullRequests('gitlab')).toBe(false);
    expect(supportsPullRequests(null)).toBe(false);
  });
});

