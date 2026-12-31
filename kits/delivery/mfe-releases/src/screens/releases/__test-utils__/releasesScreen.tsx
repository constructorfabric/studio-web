/**
 * What every ReleasesScreen test file shares: the services the screen reads
 * (`setUp` fills them, `calls` records each read and write), the project in
 * scope, and the waits on what the screen draws. The test files mock
 * `@gears-frontx/react` to answer `service` and `scope` from here.
 */
import { fireEvent, waitFor } from '@testing-library/react';
import { expect } from 'vitest';
import type { BuildPlanView, DeployEnvironment, Deployment, ProjectPath, ProjectTargets } from '../../../api/types';

export const service: Record<string, unknown> = {};
export const calls: { name: string; args: unknown[]; body?: unknown }[] = [];
export const scope = { project: 'p1' as string | null };

/** A read: `api.name(params).fetch()`. */
export const read = (name: string, value: unknown) => (params?: unknown) => {
  calls.push({ name, args: [params] });
  return { fetch: () => (value instanceof Error ? Promise.reject(value) : Promise.resolve(value)) };
};
/** A write: `api.name(...args).fetch(body)`. */
export const write = (name: string, value: unknown) => (...args: unknown[]) => ({
  fetch: (body?: unknown) => {
    calls.push({ name, args, body });
    return value instanceof Error ? Promise.reject(value) : Promise.resolve(value);
  },
});

export const env = (patch: Partial<DeployEnvironment>): DeployEnvironment => ({
  id: 'e-dev',
  name: 'dev',
  description: '',
  kind: 'kubernetes',
  connection_id: 'c-k8s',
  registry: 'ghcr.io/acme',
  namespace_pattern: '{project}-{environment}',
  database: 'none',
  protected: false,
  updated_by: 'u1',
  updated_at: '2026-11-01T00:00:00Z',
  ...patch,
});

export const deployment = (patch: Partial<Deployment>): Deployment => ({
  id: 'd1',
  project_id: 'p1',
  project_name: 'Shop',
  environment_id: 'e-dev',
  environment_name: 'dev',
  profile: 'prod',
  product: 'shop',
  build: 'studio-2',
  images: [],
  namespace: 'shop-dev',
  chart_sha256: '',
  chart_ref: 'oci://ghcr.io/acme/charts/shop',
  chart_version: '0.2.0',
  state: 'succeeded',
  requested_by: 'u2',
  requested_by_name: 'Ann',
  requested_at: '2026-11-08T10:00:00Z',
  ...patch,
});

export const buildNode = (id: string, v: Record<string, unknown>) => ({ type_id: 'build', instance_id: id, value: v });

/** The path the server answers: the product composed, built, published, ready for dev. */
export const readyPath = (patch: Partial<ProjectPath> = {}): ProjectPath => ({
  organization_id: 'o1',
  current: 'running',
  environment_id: 'e-dev',
  steps: [
    { id: 'product', state: 'done', reason: 'The product is described (revision 3).', checklist: [] },
    { id: 'build', state: 'done', reason: 'Build studio-2 passed.', checklist: [], build_id: 'studio-2' },
    { id: 'image', state: 'done', reason: '0.2.0 is published with 1 image.', checklist: [] },
    { id: 'environment', state: 'done', reason: 'dev is ready for a deploy.', checklist: [] },
    {
      id: 'running',
      state: 'next',
      reason: 'Nothing is deployed yet.',
      checklist: [],
      action: { kind: 'deploy', label: 'Deploy', environment_id: 'e-dev' },
    },
  ],
  running_in: [],
  research_kit: false,
  ...patch,
});

export const runNode = (id: string, v: Record<string, unknown>) => ({ type_id: 'workflow_run', instance_id: id, value: v });

/**
 * The services the screen reads. By default the path carries no targets and no
 * deploys (a backend before `include`), so they are read on their own; `carry`
 * puts them in the path's answer, as a backend with `include` does.
 */
export function setUp({
  deployments,
  path,
  runs,
  carry = false,
  extraEnvironments = [],
  extraBuilds = [],
  noBuilds = false,
  builtCommit,
  plan = {},
}: {
  deployments?: Deployment[];
  path?: ProjectPath;
  runs?: ReturnType<typeof runNode>[];
  carry?: boolean;
  extraEnvironments?: ProjectTargets['environments'];
  extraBuilds?: ReturnType<typeof buildNode>[];
  /** No build on record at all. */
  noBuilds?: boolean;
  /** The commit studio-2 built. */
  builtCommit?: string;
  /** What the build plan answers beyond a plan with nothing missing. */
  plan?: Partial<BuildPlanView>;
} = {}) {
  calls.length = 0;
  for (const k of Object.keys(service)) delete service[k];
  const targets: ProjectTargets = {
    organization_id: 'o1',
    project_name: 'Shop',
    environments: [
      { environment: env({}), namespace: 'shop-dev' },
      { environment: env({ id: 'e-prod', name: 'prod', promote_from: 'e-dev', protected: true }), namespace: 'shop-prod' },
      ...extraEnvironments,
    ],
    bindings: [{ profile: 'prod', environment_id: 'e-dev' }],
    secrets: [],
  };
  const builds = noBuilds ? [] : [
    buildNode('n2', {
      build_id: 'studio-2',
      where: 'studio',
      status: 'passed',
      product: 'shop',
      started_at: '2026-11-08T09:00:00Z',
      finished_at: '2026-11-08T09:10:00Z',
      chart: { reference: 'oci://ghcr.io/acme/charts/shop', version: '0.2.0' },
      ...(builtCommit ? { commit: builtCommit } : {}),
    }),
    buildNode('n3', {
      build_id: 'desktop-3',
      where: 'desktop',
      status: 'failed',
      product: 'shop',
      started_at: '2026-11-09T09:00:00Z',
      failure: 'gear `billing` does not compile',
      failure_step: 'images',
    }),
    ...extraBuilds,
  ];
  const deploys = { items: deployments ?? [deployment({})], total: 1 };
  const answer = path ?? readyPath();
  Object.assign(service, {
    targets: read('targets', targets),
    deployments: read('deployments', deploys),
    nodes: (params: { type: string }) => {
      calls.push({ name: 'nodes', args: [params] });
      const page =
        params.type === 'build'
          ? { nodes: builds }
          : params.type === 'workflow_run'
            ? { nodes: runs ?? [] }
            : { nodes: [] };
      return { fetch: () => Promise.resolve(page) };
    },
    connections: read('connections', {
      items: [
        { id: 'c-k8s', label: 'Acme cluster', account: 'kube' },
        { id: 'c-research', label: 'Research account', account: 'r1' },
      ],
    }),
    environments: read('environments', { items: [], total: 0, may_manage: true }),
    tenantUsers: read('tenantUsers', { items: [] }),
    projectConfig: read('projectConfig', { value: {} }),
    createDeployment: write('createDeployment', deployment({ id: 'd9', state: 'awaiting_approval' })),
    productDescription: read('productDescription', { latest: null }),
    saveBindings: write('saveBindings', { items: [], total: 0 }),
    projectPath: read('projectPath', carry ? { ...answer, targets, deployments: deploys } : answer),
    deployment: read('deployment', deployment({})),
    deploymentLogs: read('deploymentLogs', { containers: [] }),
    myResearchProjects: read('myResearchProjects', { connection_id: 'c-research', items: [{ id: 'rp', name: 'ML team' }], total: 1 }),
    myResearchHardware: read('myResearchHardware', { items: [{ id: 'gpu', name: 'GPU', trial: true }], total: 1 }),
    createProjectEnvironment: write('createProjectEnvironment', env({ id: 'e-research', name: 'Research ML team', kind: 'research', research_project: 'rp' })),
    startBuild: write('startBuild', { build_id: 'research-7', run_id: 'r7', namespace: 'shop' }),
    buildPlan: write('buildPlan', {
      environment_id: 'e-dev',
      environment: 'dev',
      profile: 'prod',
      namespace: 'shop-dev',
      build_namespace: 'shop-dev',
      registry_prefix: 'ghcr.io/acme/shop',
      image_repositories: ['ghcr.io/acme/shop/web'],
      sources: [{ id: 'home', repository: 'acme/shop', ref: 'main' }],
      warnings: [],
      refusal: null,
      images: [],
      build_secrets: [],
      inputs: [],
      next_steps: [],
      ...plan,
    } satisfies BuildPlanView),
    setConfigSecret: write('setConfigSecret', { environment_id: 'e-dev', key: 'NPMRC' }),
    deployBuiltImages: write('deployBuiltImages', deployment({ id: 'd8', state: 'queued', environment_id: 'e-research' })),
    buildImages: read('buildImages', { items: [], total: 0 }),
    researchBuildImages: read('researchBuildImages', { items: [], total: 0 }),
    deploymentStatus: read('deploymentStatus', { deployment: deployment({}), workloads: [], hosts: [] }),
    taskRun: read('taskRun', { id: 'r', state: 'running' }),
    projectBuild: read('projectBuild', { kind: 'gears', images: [] }),
    saveProjectBuild: write('saveProjectBuild', { kind: 'gears', images: [] }),
    projectBuildFile: read('projectBuildFile', { kind: 'gears', images: [] }),
    // The Build tab's plan: nothing found until a test says otherwise.
    buildSetup: read('buildSetup', { parts: [], configuration: {}, stale_parts: [], open_questions: [], image_reference: '{registry}/{project}/{image}:sha-{commit12}', notes: [] }),
    saveBuildConfiguration: write('saveBuildConfiguration', { parts: [], configuration: {}, stale_parts: [], open_questions: [], image_reference: '', notes: [] }),
    // A repository with no Dockerfile: the form opens with every setting.
    projectBuildDetected: read('projectBuildDetected', { build: null, required_args: [], dockerfiles: [], notes: [] }),
    buildRefs: read('buildRefs', {
      repository: 'acme/shop',
      base_branch: 'main',
      suggested: 'feature/form',
      synced: true,
      total: 2,
      items: [
        { name: 'feature/form', commit: 'abcdef1234567890', committed_at: '2026-12-02T10:00:00Z', subject: 'Fix the form' },
        { name: 'main', commit: '1234567abcdef', committed_at: '2026-12-01T10:00:00Z', subject: null },
      ],
    }),
  });
}

/** Waits for an element, as the screen reads its answers. */
export const el = (selector: string) =>
  waitFor(() => {
    const e = document.querySelector(selector);
    if (!e) throw new Error(`not yet: ${selector}`);
    return e as HTMLElement;
  });

/** Starts the build from the build dialog the Build button opened, once its plan is read. */
export async function startFromDialog() {
  const start = (await el('[data-build-dialog-start]')) as HTMLButtonElement;
  await waitFor(() => expect(start.disabled).toBe(false));
  fireEvent.click(start);
}

/** Picks a stage on the release map. */
export const openStage = async (stage: string) => {
  fireEvent.click(await el(`[data-stage="${stage}"]`));
  return el(`[data-release-stage="${stage}"]`);
};
