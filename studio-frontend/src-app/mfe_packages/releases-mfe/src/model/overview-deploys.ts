/**
 * What Project › Overview's Deployments section says of each environment the
 * project may deploy to: the latest deploy there (not a preview, which runs
 * beside the environment, ADR-0055 §2), its state and the version it carried.
 */

import type { Deployment, DeploymentState, ProjectPath } from '../api/types';
import { shortCommit } from './environments';

export interface EnvironmentDeploy {
  environmentId: string;
  name: string;
  /** The latest deploy there; null when nothing was ever deployed. */
  state: DeploymentState | null;
  /** A taken-out release says so: nothing of the project runs there now. */
  uninstalled: boolean;
  /** The chart version, else the commit, else the build it came from. */
  version: string | null;
  at: string | null;
}

export function versionOf(d: Pick<Deployment, 'chart_version' | 'commit' | 'build'>): string | null {
  return d.chart_version || shortCommit(d.commit) || d.build || null;
}

/** One row per environment, in the order the server lists them. */
export function environmentDeploys(path: Pick<ProjectPath, 'targets' | 'deployments'> | null | undefined): EnvironmentDeploy[] {
  const environments = path?.targets?.environments ?? [];
  const deployments = path?.deployments?.items ?? [];
  return environments.map(({ environment }) => {
    // Newest first, as the server lists them.
    const latest = deployments.find((d) => d.environment_id === environment.id && !d.preview) ?? null;
    return {
      environmentId: environment.id,
      name: environment.name,
      state: latest?.state ?? null,
      uninstalled: (latest?.action ?? 'install') === 'uninstall',
      version: latest ? versionOf(latest) : null,
      at: latest ? (latest.decided_at ?? latest.requested_at) : null,
    };
  });
}
