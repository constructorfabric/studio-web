// @vitest-environment node
import { describe, expect, it } from 'vitest';
import type { Connection, DeployEnvironment } from '../api/types';
import { connectionUses } from './connection-uses';

const connection = (id: string, provider: string, scope = 'organization'): Connection => ({
  id,
  owner_tenant_id: 'o',
  provider,
  label: id,
  account: '',
  base_url: '',
  scope,
  secret_ref: '',
  created_at_epoch_secs: 0,
});

const env = (name: string, connection_id: string, registry_connection_id?: string): DeployEnvironment =>
  ({ id: name, name, connection_id, registry_connection_id }) as DeployEnvironment;

describe('what deploys with a cluster or a registry', () => {
  it('lists the clusters, then the registries, each with its environments', () => {
    const uses = connectionUses(
      [
        connection('r1', 'registry'),
        connection('k1', 'kubernetes'),
        connection('gh', 'github'),
        connection('k2', 'kubernetes', 'personal'),
        connection('k3', 'kubernetes'),
      ],
      [env('dev', 'k1', 'r1'), env('prod', 'k1'), env('lab', 'research-1')]
    );
    expect(uses.map((u) => [u.connection.id, u.environments])).toEqual([
      ['k1', ['dev', 'prod']],
      ['k3', []],
      ['r1', ['dev']],
    ]);
  });
});
