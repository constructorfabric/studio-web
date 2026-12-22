/**
 * What deploys with each of the organization's clusters and registries: the
 * kit's word on Admin › Connections (the shell's `admin.connections.content`
 * slot), which used to be the connections table's Used by column.
 */

import type { Connection, DeployEnvironment } from '../api/types';
import { clusterConnections, environmentsByConnection, registryConnections } from './environments';

/** One of the organization's clusters or registries, and the environments that deploy with it. */
export interface ConnectionUse {
  connection: Connection;
  environments: string[];
}

/** Clusters first, then registries, each with its environments by name; never a personal connection. */
export function connectionUses(connections: readonly Connection[], environments: readonly DeployEnvironment[]): ConnectionUse[] {
  const uses = environmentsByConnection(environments);
  return [...clusterConnections(connections), ...registryConnections(connections)].map((connection) => ({
    connection,
    environments: uses.get(connection.id) ?? [],
  }));
}
