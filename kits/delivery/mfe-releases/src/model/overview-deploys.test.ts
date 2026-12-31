// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { Deployment, ProjectPath } from '../api/types';
import { environmentDeploys, versionOf } from './overview-deploys';

const env = (id: string, name: string) => ({
  environment: { id, name } as never,
  namespace: `p-${name}`,
});
const deploy = (over: Partial<Deployment>): Deployment =>
  ({
    id: 'd',
    environment_id: 'e1',
    state: 'succeeded',
    requested_at: '2026-12-01T10:00:00Z',
    commit: 'abcdef1234567',
    chart_version: null,
    build: null,
    ...over,
  }) as Deployment;
const path = (environments: ReturnType<typeof env>[], items: Deployment[]): Pick<ProjectPath, 'targets' | 'deployments'> => ({
  targets: { organization_id: 'o', project_name: 'p', environments, bindings: [] },
  deployments: { items, total: items.length },
});

describe('environmentDeploys', () => {
  it("gives each environment its latest deploy, newest first as listed, and skips previews", () => {
    const rows = environmentDeploys(
      path(
        [env('e1', 'dev'), env('e2', 'prod')],
        [
          deploy({ id: 'preview', environment_id: 'e1', state: 'failed', preview: { name: 'pr-1' } as never }),
          deploy({ id: 'new', environment_id: 'e1', state: 'running', chart_version: '1.4.0' }),
          deploy({ id: 'old', environment_id: 'e1', state: 'succeeded' }),
        ]
      )
    );
    expect(rows).toEqual([
      { environmentId: 'e1', name: 'dev', state: 'running', uninstalled: false, version: '1.4.0', at: '2026-12-01T10:00:00Z' },
      { environmentId: 'e2', name: 'prod', state: null, uninstalled: false, version: null, at: null },
    ]);
  });

  it('says when the latest deploy took the release out', () => {
    const [row] = environmentDeploys(path([env('e1', 'dev')], [deploy({ action: 'uninstall' })]));
    expect(row.uninstalled).toBe(true);
  });

  it('has nothing to say without targets', () => {
    expect(environmentDeploys(null)).toEqual([]);
    expect(environmentDeploys({ targets: null, deployments: null })).toEqual([]);
  });
});

describe('versionOf', () => {
  it('prefers the chart version, then the short commit, then the build', () => {
    expect(versionOf({ chart_version: '2.0.0', commit: 'abc', build: 'b' })).toBe('2.0.0');
    expect(versionOf({ chart_version: null, commit: 'abcdef1234567', build: 'b' })).toBe('abcdef12');
    expect(versionOf({ chart_version: null, commit: null, build: 'b-7' })).toBe('b-7');
    expect(versionOf({ chart_version: null, commit: null, build: null })).toBeNull();
  });
});
