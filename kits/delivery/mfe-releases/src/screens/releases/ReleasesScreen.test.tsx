import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { openScreen } from '@constructor-studio/mfe-shared';
import { stubResizeObserver } from '@constructor-studio/shell-sdk/testing';
import type { BuildPlanView, DeployEnvironment, Deployment, ProjectPath, ProjectTargets } from '../../api/types';

// The lists are the kit's DataGrid, which measures its header.
stubResizeObserver();

const { service, calls, scope } = vi.hoisted(() => ({
  service: {} as Record<string, unknown>,
  calls: [] as { name: string; args: unknown[]; body?: unknown }[],
  scope: { project: 'p1' as string | null },
}));

vi.mock('../../i18n', () => {
  const t = (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key);
  t.count = (key: string, count: number) => `${key}_${count === 1 ? 'one' : 'many'} ${count}`;
  return { useReleasesTranslations: () => ({ t, loading: false }) };
});
vi.mock('@constructor-studio/mfe-shared', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@constructor-studio/mfe-shared')>()),
  useHostChrome: () => ({ containerRef: { current: null }, dataTheme: 'light', language: 'en' }),
  openScreen: vi.fn(),
}));
vi.mock('@gears-frontx/react', async (importOriginal) => ({
  ...(await importOriginal<typeof import('@gears-frontx/react')>()),
  apiRegistry: { getService: () => service },
  useSharedProperty: () => scope.project,
  useMfeBridge: () => null,
  // The shared path strip's own dictionary: its words as `path.<key>`.
  useScreenTranslations: () => ({ isLoaded: true }),
  useTranslation: () => ({ language: 'en', t: (key: string) => `path.${key.split(':').pop()}` }),
}));

import { ReleasesScreen } from './ReleasesScreen';
import { OTHER_REF } from './BuildRef';

/** A read: `api.name(params).fetch()`. */
const read = (name: string, value: unknown) => (params?: unknown) => {
  calls.push({ name, args: [params] });
  return { fetch: () => (value instanceof Error ? Promise.reject(value) : Promise.resolve(value)) };
};
/** A write: `api.name(...args).fetch(body)`. */
const write = (name: string, value: unknown) => (...args: unknown[]) => ({
  fetch: (body?: unknown) => {
    calls.push({ name, args, body });
    return value instanceof Error ? Promise.reject(value) : Promise.resolve(value);
  },
});

const env = (patch: Partial<DeployEnvironment>): DeployEnvironment => ({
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

const deployment = (patch: Partial<Deployment>): Deployment => ({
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

const buildNode = (id: string, v: Record<string, unknown>) => ({ type_id: 'build', instance_id: id, value: v });

/** The path the server answers: the product composed, built, published, ready for dev. */
const readyPath = (patch: Partial<ProjectPath> = {}): ProjectPath => ({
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

const runNode = (id: string, v: Record<string, unknown>) => ({ type_id: 'workflow_run', instance_id: id, value: v });

/**
 * The services the screen reads. By default the path carries no targets and no
 * deploys (a backend before `include`), so they are read on their own; `carry`
 * puts them in the path's answer, as a backend with `include` does.
 */
function setUp({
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
const el = (selector: string) =>
  waitFor(() => {
    const e = document.querySelector(selector);
    if (!e) throw new Error(`not yet: ${selector}`);
    return e as HTMLElement;
  });

/** Starts the build from the build dialog the Build button opened, once its plan is read. */
async function startFromDialog() {
  const start = (await el('[data-build-dialog-start]')) as HTMLButtonElement;
  await waitFor(() => expect(start.disabled).toBe(false));
  fireEvent.click(start);
}

/** Picks a stage on the release map. */
const openStage = async (stage: string) => {
  fireEvent.click(await el(`[data-stage="${stage}"]`));
  return el(`[data-release-stage="${stage}"]`);
};

describe('ReleasesScreen', () => {
  beforeEach(() => {
    scope.project = 'p1';
    window.history.replaceState(null, '', '/');
    setUp();
  });
  afterEach(() => {
    vi.clearAllMocks();
    window.history.replaceState(null, '', '/');
  });

  it('asks for a project when none is open', () => {
    scope.project = null;
    render(<ReleasesScreen bridge={null} />);
    expect(screen.getByText('no_project')).toBeTruthy();
  });

  describe('the project path, Build to Deploy', () => {
    it("draws the path step's states and causes numbered as on the whole path, and opens on the stage that failed", async () => {
      render(<ReleasesScreen bridge={null} />);
      const strip = await el('[data-project-path]');
      await waitFor(() =>
        expect([...strip.querySelectorAll('[data-stage]')].map((n) => `${n.getAttribute('data-stage')}:${n.getAttribute('data-stage-state')}`)).toEqual([
          'build:done',
          'images:done',
          'environment:done',
          'deploy:current',
        ])
      );
      // The server's words, under the same numbers as on Overview.
      expect(strip.querySelector('[data-stage="build"]')?.getAttribute('title')).toContain('6.');
      expect(strip.querySelector('[data-stage="build"]')?.getAttribute('title')).toContain('Build studio-2 passed.');
      expect(strip.querySelector('[data-stage="deploy"] [data-mark]')?.textContent).toBe('9');
      // The page opens on the stage its builds say needs attention: a chip is a tab of the panel.
      expect((await el('[data-release-stage]')).getAttribute('data-release-stage')).toBe('build');
      const build = document.getElementById('release-stage-build');
      expect(build?.getAttribute('aria-selected')).toBe('true');
      expect(build?.getAttribute('aria-controls')).toBe('release-stage-panel');
      expect(document.querySelector('[data-release-overview]')).toBeNull();
      expect(document.querySelector('[data-release-map]')).toBeNull();
    });

    it("draws the server's stages as sent", async () => {
      setUp({
        path: readyPath({
          stages: [
            { id: 'build', number: 6, state: 'done', cause: 'Build studio-2 passed.', tab: 'releases', focus: false },
            { id: 'images', number: 7, state: 'done', cause: '0.2.0 is published.', tab: 'releases', focus: false },
            { id: 'environment', number: 8, state: 'blocked', cause: '1 thing is missing before a deploy to dev.', tab: 'releases', focus: true, action: { kind: 'provide_secret', label: 'Provide it' } },
            { id: 'deploy', number: 9, state: 'todo', cause: 'Waits for the steps before it.', tab: 'releases', focus: false },
          ],
        }),
      });
      render(<ReleasesScreen bridge={null} />);
      await waitFor(() => expect(document.querySelector('[data-stage="environment"]')?.getAttribute('data-stage-state')).toBe('blocked'));
      expect(document.querySelector('[data-focus]')?.getAttribute('data-stage')).toBe('environment');
      // Picking it shows its stage under the strip, and its cause on the line.
      fireEvent.click(document.querySelector('[data-stage="environment"]') as HTMLElement);
      expect((await el('[data-release-stage]')).getAttribute('data-release-stage')).toBe('environment');
      expect(document.querySelector('[data-stage-detail]')?.textContent).toContain('1 thing is missing');
      // Its action is the screen's own: the Environment stage, where a secret is given.
      fireEvent.click(await el('[data-stage-action="provide_secret"]'));
      expect((await el('[data-release-stage]')).getAttribute('data-release-stage')).toBe('environment');
    });

    it('shows one stage at a time and keeps the stage in the address', async () => {
      render(<ReleasesScreen bridge={null} />);
      await openStage('environment');
      expect(document.querySelector('[data-stage-panel="build"]')).toBeNull();
      expect(window.location.search).toContain('rel.stage=environment');
      await openStage('deploy');
      expect(document.querySelector('[data-stage-panel="environment"]')).toBeNull();
      expect(window.location.search).toContain('rel.stage=deploy');
    });

    it('opens on the stage, the build and the environment the address names', async () => {
      window.history.replaceState(null, '', '/?screen=releases;project=p1&rel.stage=images&rel.build=studio-2');
      render(<ReleasesScreen bridge={null} />);
      const panel = await el('[data-release-stage="images"]');
      await waitFor(() => expect(panel.querySelector('[data-images-build]')?.getAttribute('data-images-build')).toBe('studio-2'));
      expect(panel.querySelector('[data-build-chart]')?.textContent).toContain('oci://ghcr.io/acme/charts/shop:0.2.0');
      expect(panel.querySelector('[data-images-fits]')?.textContent).toBe('images_fits_count_many 2');
    });

    it('Can go to opens Environment on the environments that take the images', async () => {
      setUp({
        extraEnvironments: [
          { environment: env({ id: 'e-research', name: 'research-ml', kind: 'research', research_project: 'rp', project_id: 'p1' }), namespace: 'shop' },
        ],
      });
      window.history.replaceState(null, '', '/?rel.stage=images&rel.build=studio-2');
      render(<ReleasesScreen bridge={null} />);
      fireEvent.click(await el('[data-images-fits="2"]'));
      const envs = await el('[data-release-stage="environment"]');
      expect(window.location.search).toContain('rel.envs.f.fits=yes');
      await waitFor(() =>
        expect([...envs.querySelectorAll('[data-ladder-row]')].map((r) => r.getAttribute('data-ladder-row'))).toEqual(['dev', 'prod'])
      );
    });
  });

  describe('Deploy', () => {
    it('deploys the chosen images to the chosen environment, which waits for approval when protected', async () => {
      render(<ReleasesScreen bridge={null} />);
      const envs = await openStage('environment');
      const prodRow = () => envs.querySelector('[data-ladder-row="prod"]')?.closest('tr') as HTMLElement | null;
      const prod = await waitFor(() => {
        const row = prodRow();
        if (!row) throw new Error('not yet');
        return row;
      });
      expect(prod.querySelector('[data-ladder-fit]')?.getAttribute('data-ladder-fit')).toBe('yes');
      fireEvent.click(prod.querySelector('[data-ladder-choose]') as HTMLElement);
      await waitFor(() => expect(prodRow()?.querySelector('[data-ladder-selected]')).toBeTruthy());
      expect(window.location.search).toContain('rel.env=e-prod');
      fireEvent.click(await el('[data-environment-next]'));
      const deploy = await el('[data-release-stage="deploy"]');
      expect(deploy.querySelector('[data-deploy-plan-environment]')?.textContent).toContain('prod');
      fireEvent.click(deploy.querySelector('[data-deploy-run]') as HTMLElement);
      await waitFor(() => expect(calls.some((c) => c.name === 'createDeployment')).toBe(true));
      const asked = calls.find((c) => c.name === 'createDeployment');
      expect(asked?.args).toEqual(['p1']);
      expect(asked?.body).toEqual({ environment_id: 'e-prod', build: 'studio-2' });
      expect(await screen.findByText(/asked_waits/)).toBeTruthy();
    });

    it('a deploy to a Research environment goes by the deploy-only route', async () => {
      setUp({
        path: readyPath({ research_kit: true, research: { state: 'signed_in', connection_id: 'c-research' } }),
        extraEnvironments: [
          { environment: env({ id: 'e-research', name: 'research-ml', kind: 'research', research_project: 'rp', project_id: 'p1' }), namespace: 'shop' },
        ],
        extraBuilds: [
          buildNode('r1', {
            build_id: 'research-1',
            where: 'research',
            status: 'passed',
            environment_id: 'e-research',
            started_at: '2026-11-10T09:00:00Z',
            finished_at: '2026-11-10T09:20:00Z',
            images: [
              { app: 'api-gateway', image: 'research-image/studioweb/api-gateway:i1' },
              { app: 'ui', image: 'research-image/studioweb/ui:i2' },
              { app: 'studio-database-postgres', image: 'research-image/studioweb/postgres:i3' },
            ],
          }),
        ],
      });
      // What Research says of each image now, not what the build's record says.
      service.researchBuildImages = read('researchBuildImages', {
        items: [
          { app: 'api-gateway', image: 'research-image/studioweb/api-gateway:i1', status: 'built' },
          { app: 'ui', image: 'research-image/studioweb/ui:i2', status: 'failed', message: 'npm ci failed' },
          { app: 'studio-database-postgres', image: 'research-image/studioweb/postgres:i3', status: 'built' },
        ],
        total: 3,
      });
      render(<ReleasesScreen bridge={null} />);
      // The passed Research build is the images' build: three, in Research.
      const images = await openStage('images');
      await waitFor(() => expect(images.querySelector('[data-images-build]')?.getAttribute('data-images-build')).toBe('research-1'));
      expect(document.querySelector('[data-stage="images"]')?.getAttribute('aria-selected')).toBe('true');
      // One row per image on the shared grid: where it lives, whether it can run.
      await waitFor(() => expect(images.querySelectorAll('[data-build-image]').length).toBe(3));
      expect([...images.querySelectorAll('[data-image-place]')].map((e) => e.getAttribute('data-image-place'))).toEqual([
        'research',
        'research',
        'research',
      ]);
      await waitFor(() =>
        expect([...images.querySelectorAll('[data-image-status]')].map((e) => e.getAttribute('data-image-status'))).toEqual([
          'ready',
          'ready',
          'failed',
        ])
      );
      expect(images.querySelector('[data-image-status="failed"]')?.getAttribute('title')).toBe('npm ci failed');
      expect(calls.find((c) => c.name === 'researchBuildImages')?.args[0]).toMatchObject({ buildId: 'research-1' });
      // The search narrows the rows.
      fireEvent.change(screen.getByPlaceholderText('search_images'), { target: { value: 'postgres' } });
      await waitFor(() => expect(images.querySelectorAll('[data-build-image]').length).toBe(1));
      fireEvent.change(screen.getByPlaceholderText('search_images'), { target: { value: '' } });
      // A passed build is deployable from Images.
      fireEvent.click(images.querySelector('[data-images-deploy]') as HTMLElement);
      const deploy = await el('[data-release-stage="deploy"]');
      expect(window.location.search).toContain('rel.env=e-research');
      fireEvent.click(deploy.querySelector('[data-deploy-run]') as HTMLElement);
      await waitFor(() => expect(calls.some((c) => c.name === 'deployBuiltImages')).toBe(true));
      const asked = calls.find((c) => c.name === 'deployBuiltImages');
      expect(asked?.args).toEqual(['p1', 'research-1']);
      expect(asked?.body).toEqual({ environment_id: 'e-research' });
      expect(calls.some((c) => c.name === 'createDeployment')).toBe(false);
    });

    it('says why the images cannot go to the chosen environment and keeps Deploy off', async () => {
      window.history.replaceState(null, '', '/?rel.stage=deploy&rel.build=desktop-3');
      render(<ReleasesScreen bridge={null} />);
      const deploy = await el('[data-release-stage="deploy"]');
      await waitFor(() => expect(deploy.querySelector('[data-deploy-why]')?.textContent).toBe('deploy_needs_images'));
      expect((deploy.querySelector('[data-deploy-run]') as HTMLButtonElement).disabled).toBe(true);
    });

    it('asks before an uninstall and sends it only on confirm', async () => {
      render(<ReleasesScreen bridge={null} />);
      await openStage('deploy');
      fireEvent.click(await el('[data-deploy-uninstall]'));
      expect(await screen.findByText(/uninstall_title/)).toBeTruthy();
      expect(calls.some((c) => c.name === 'createDeployment')).toBe(false);
      fireEvent.click(document.querySelector('[data-confirm]') as HTMLElement);
      await waitFor(() => expect(calls.some((c) => c.name === 'createDeployment')).toBe(true));
      expect(calls.find((c) => c.name === 'createDeployment')?.body).toEqual({
        environment_id: 'e-dev',
        product: 'shop',
        profile: 'prod',
        action: 'uninstall',
      });
    });

    it('a deploy that succeeded opens the running product in a new tab, on the stage and in its detail', async () => {
      const url = 'https://studio-glasshouse.example/fragments-playground/learner-app/';
      setUp({
        deployments: [
          deployment({ id: 'd6', outcome: `shop installed into shop-dev; runs at ${url}`, public_url: url }),
        ],
      });
      service.deployment = read('deployment', deployment({ id: 'd6', public_url: url }));
      render(<ReleasesScreen bridge={null} />);
      const stage = await openStage('deploy');
      const open = (await waitFor(() => {
        const a = stage.querySelector('[data-deploy-url] a[data-open-product]');
        if (!a) throw new Error('not yet');
        return a;
      })) as HTMLAnchorElement;
      expect(open.getAttribute('href')).toBe(url);
      expect(open.getAttribute('target')).toBe('_blank');
      expect(open.getAttribute('rel')).toContain('noopener');
      expect(open.textContent).toBe('open_product');
      fireEvent.click(stage.querySelector('[data-deploy-open-detail]') as HTMLElement);
      const detail = await el('[data-deployment-detail="d6"] [data-deployment-url] a[data-open-product]');
      expect(detail.getAttribute('href')).toBe(url);
      expect(detail.getAttribute('target')).toBe('_blank');
    });

    it('a deploy that failed offers no product to open', async () => {
      setUp({ deployments: [deployment({ id: 'd7', state: 'failed', outcome: 'boom at https://shop.example' })] });
      render(<ReleasesScreen bridge={null} />);
      const stage = await openStage('deploy');
      await waitFor(() => expect(stage.querySelector('[data-deploy-current]')).toBeTruthy());
      expect(stage.querySelector('[data-open-product]')).toBeNull();
    });

    it('a failed deploy shows its cause on the path and on the stage, which the page opens on', async () => {
      const ready = readyPath();
      setUp({
        noBuilds: true,
        deployments: [deployment({ id: 'd5', state: 'failed', outcome: 'ImagePullBackOff: denied\nmore' })],
        path: {
          ...ready,
          steps: [
            ...ready.steps.slice(0, 4),
            { id: 'running', state: 'failed', reason: 'The deploy to dev failed: ImagePullBackOff: denied', checklist: [], deployment_id: 'd5' },
          ],
        },
      });
      render(<ReleasesScreen bridge={null} />);
      const deploy = await el('[data-release-stage="deploy"]');
      expect(document.querySelector('[data-stage="deploy"]')?.getAttribute('data-stage-state')).toBe('failed');
      expect(document.querySelector('[data-stage="deploy"]')?.getAttribute('title')).toContain('ImagePullBackOff: denied');
      // The path's note says it once, on the stage.
      expect(deploy.textContent).toContain('ImagePullBackOff: denied');
      fireEvent.click(deploy.querySelector('[data-deploy-open-detail]') as HTMLElement);
      expect(await el('[data-deployment-detail="d5"]')).toBeTruthy();
    });

    it('lists the deploys under it: search, a row opens what the deploy said, and an earlier one deploys again', async () => {
      setUp({
        deployments: [
          deployment({ id: 'd1', product: 'shop', reason: 'first try' }),
          deployment({ id: 'd2', product: 'billing', environment_name: 'prod', environment_id: 'e-prod', namespace: 'billing-prod' }),
          deployment({ id: 'd0', product: 'shop', chart_version: '0.1.0', requested_at: '2026-11-01T10:00:00Z' }),
        ],
      });
      render(<ReleasesScreen bridge={null} />);
      await openStage('deploy');
      await waitFor(() => expect(document.querySelectorAll('[data-deploy-history-row]').length).toBe(3));
      fireEvent.click(document.querySelector('[data-deploy-history-row="d1"]')?.closest('tr') as HTMLElement);
      const detail = await el('[data-deploy-history-detail="d1"]');
      expect(detail.textContent).toContain('first try');
      // In place: the row right under the deploy's own, inside the table.
      const d1 = document.querySelector('[data-deploy-history-row="d1"]')?.closest('tr');
      expect(detail.closest('tr[data-grid-row-detail]')?.previousElementSibling).toBe(d1);
      expect(d1?.getAttribute('aria-expanded')).toBe('true');
      // What runs there now is not deployed again from here.
      expect(detail.querySelector('[data-deploy-again]')).toBeNull();
      fireEvent.click(document.querySelector('[data-deploy-history-row="d0"]')?.closest('tr') as HTMLElement);
      const earlier = await el('[data-deploy-history-detail="d0"]');
      fireEvent.click(earlier.querySelector('[data-deploy-again="d0"]') as HTMLElement);
      await waitFor(() => expect(calls.some((c) => c.name === 'createDeployment')).toBe(true));
      expect(calls.find((c) => c.name === 'createDeployment')?.body).toEqual({ environment_id: 'e-dev', redeploy_of: 'd0' });
      const search = screen.getByPlaceholderText('search_deploys');
      fireEvent.change(search, { target: { value: 'billing-prod' } });
      await waitFor(() => expect(document.querySelectorAll('[data-deploy-history-row]').length).toBe(1));
      expect(document.querySelector('[data-deploy-history-row="d2"]')).toBeTruthy();
    });
  });

  it('binds a profile to an environment on Environment, keeping the others', async () => {
    render(<ReleasesScreen bridge={null} />);
    await openStage('environment');
    const prod = (await el('[data-binding-environment="prod"] select')) as HTMLSelectElement;
    fireEvent.change(prod, { target: { value: 'prod' } });
    fireEvent.click(document.querySelector('[data-bindings-save]') as HTMLElement);
    await waitFor(() => expect(calls.some((c) => c.name === 'saveBindings')).toBe(true));
    const saved = calls.find((c) => c.name === 'saveBindings');
    expect(saved?.args).toEqual(['p1']);
    expect(saved?.body).toEqual({
      items: [
        { profile: 'prod', environment_id: 'e-dev' },
        { profile: 'prod', environment_id: 'e-prod' },
      ],
    });
  });

  describe('Build', () => {
    it('lists the builds: the newest open, a failed one with whose it is to fix, and its images on Images', async () => {
      setUp({ deployments: [] });
      render(<ReleasesScreen bridge={null} />);
      const failed = await el('[data-build-card="desktop-3"]');
      expect(failed.querySelector('[data-build-cause="gear"]')?.textContent).toContain('Gear billing fails');
      await waitFor(() => expect(document.querySelectorAll('[data-product-build]').length).toBe(2));
      expect(document.querySelector('[data-product-build="desktop-3"]')?.hasAttribute('data-product-build-open')).toBe(true);
      // A click on another row opens it under that row instead; a second click closes it.
      const row = () => document.querySelector('[data-product-build="studio-2"]')?.closest('tr') as HTMLElement;
      fireEvent.click(row());
      const card = await el('[data-build-card="studio-2"]');
      expect(document.querySelector('[data-build-card="desktop-3"]')).toBeNull();
      expect(card.closest('tr[data-grid-row-detail]')?.previousElementSibling).toBe(row());
      // What it made is the Images stage's.
      fireEvent.click(card.querySelector('[data-build-see-images]') as HTMLElement);
      expect((await el('[data-release-stage="images"]')).querySelector('[data-images-build]')?.getAttribute('data-images-build')).toBe('studio-2');
      expect(window.location.search).toContain('rel.build=studio-2');
    });

    it("lists the CI runs folded under the builds, in a grid that searches them", async () => {
      setUp({
        deployments: [],
        runs: [
          runNode('r1', { workflow: 'ci', title: 'Fix the cart', branch: 'main', sha: 'aaaaaaa1', status: 'completed', conclusion: 'success', author: 'ann', created_at: '2026-11-08T09:00:00Z' }),
          runNode('r2', { workflow: 'ci', title: 'Add billing', branch: 'main', sha: 'bbbbbbb2', status: 'completed', conclusion: 'failure', author: 'bob', created_at: '2026-11-09T09:00:00Z' }),
        ],
      });
      render(<ReleasesScreen bridge={null} />);
      const ci = await el('[data-build-in-ci]');
      expect(ci.tagName).toBe('DETAILS');
      expect(ci.hasAttribute('open')).toBe(false);
      expect(await screen.findByText('Fix the cart')).toBeTruthy();
      expect(screen.getByText('Add billing')).toBeTruthy();
      const search = screen.getByPlaceholderText('search_runs');
      fireEvent.change(search, { target: { value: 'billing' } });
      await waitFor(() => expect(screen.queryByText('Fix the cart')).toBeNull());
      expect(screen.getByText('Add billing')).toBeTruthy();
      fireEvent.change(search, { target: { value: 'nothing like it' } });
      expect(await screen.findByText('no_runs_match')).toBeTruthy();
      fireEvent.click(document.querySelector('[data-grid-clear-filters]') as HTMLElement);
      expect(await screen.findByText('Fix the cart')).toBeTruthy();
    });

    it('says Git is not installed in place of the CI runs where its gear refuses', async () => {
      setUp({ deployments: [] });
      const nodes = service.nodes as (params: { type: string }) => { fetch: () => Promise<unknown> };
      service.nodes = (params: { type: string }) =>
        params.type === 'workflow_run'
          ? {
              fetch: () =>
                Promise.reject(
                  Object.assign(new Error('Request failed with status code 400'), {
                    response: {
                      status: 400,
                      data: { context: { violations: [{ type: 'KIT_NOT_INSTALLED', subject: 'project-git', description: 'not here' }] } },
                    },
                  })
                ),
            }
          : nodes(params);
      render(<ReleasesScreen bridge={null} />);
      const ci = await el('[data-build-in-ci]');
      await waitFor(() => expect(ci.querySelector('[data-kit-absent="project-git"]')).toBeTruthy());
      expect(ci.textContent).not.toContain('Request failed');
    });

    it('a failed build names its gear under Build and its cause leads to the gear', async () => {
      setUp({
        path: readyPath({
          current: 'build',
          steps: [
            { id: 'product', state: 'done', reason: '', checklist: [] },
            {
              id: 'build',
              state: 'failed',
              reason: 'Build b3 failed: Gear billing did not build.',
              checklist: [],
              build_id: 'b3',
              cause: {
                code: 'GEAR_BUILD_FAILED',
                summary: 'Gear billing did not build.',
                gear: 'billing',
                lines: ['error: gear `billing` · help: currency is required'],
                actions: [
                  { kind: 'open_gear', label: 'Open the gear', gear: 'billing' },
                  { kind: 'retry', label: 'Build again' },
                ],
              },
            },
          ],
        }),
      });
      render(<ReleasesScreen bridge={null} />);
      const cause = await el('[data-release-stage="build"] [data-path-open="build"] [data-failure-cause="GEAR_BUILD_FAILED"]');
      expect(cause.textContent).toContain('gear `billing`');
      fireEvent.click(cause.querySelector('[data-path-action="open_gear"]') as HTMLElement);
      expect(openScreen).toHaveBeenCalledWith(null, '/product');
    });

    it('a running Research build shows how far it got in the map and under Build', async () => {
      setUp({
        path: readyPath({ research_kit: true, research: { state: 'signed_in', connection_id: 'c-research' } }),
        extraBuilds: [
          buildNode('r1', {
            build_id: 'research-1',
            where: 'research',
            status: 'running',
            step: 'images',
            started_at: '2026-11-10T09:00:00Z',
          }),
        ],
      });
      render(<ReleasesScreen bridge={null} />);
      const build = await el('[data-release-stage="build"]');
      // The path is the server's: it says the build that ran last (studio-2), and the stage shows the one running.
      expect(document.querySelector('[data-stage="build"]')?.getAttribute('aria-selected')).toBe('true');
      const card = await el('[data-build-card="research-1"]');
      expect(card.querySelector('[data-research-progress]')?.getAttribute('data-research-progress')).toBe('images');
      // Build and run in Research opens the dialog on the Research target.
      fireEvent.click(build.querySelector('[data-research-open]') as HTMLElement);
      expect(await el('[data-deploy-dialog] [data-deploy-target-research]')).toBeTruthy();
    });
  });

  describe('targets and deploys from the path', () => {
    const asked = (name: string) => calls.filter((c) => c.name === name).length;

    it('takes them from the path answer and does not read them again', async () => {
      setUp({ carry: true });
      render(<ReleasesScreen bridge={null} />);
      await el('[data-stage="deploy"]');
      expect(calls.find((c) => c.name === 'projectPath')?.args).toEqual([
        { projectId: 'p1', include: 'targets,deployments' },
      ]);
      expect(asked('targets')).toBe(0);
      expect(asked('deployments')).toBe(0);
    });

    it('reads them on their own from a backend whose path does not carry them', async () => {
      render(<ReleasesScreen bridge={null} />);
      await el('[data-stage="deploy"]');
      expect(asked('targets')).toBe(1);
      expect(asked('deployments')).toBe(1);
    });

    it('reads them on their own when the path fails and shows an unreadable deployment history', async () => {
      Object.assign(service, {
        projectPath: read('projectPath', new Error('path is down')),
        deployments: read('deployments', new Error('deploys are down')),
      });
      render(<ReleasesScreen bridge={null} />);
      expect(await screen.findByText(/release_deployments_unavailable/)).toBeTruthy();
      expect(screen.getByText(/deploys are down/)).toBeTruthy();
      expect(asked('targets')).toBe(1);
      expect(asked('deployments')).toBe(1);
    });

    it('a 404 from the targets is a deployment without environments, not an error', async () => {
      Object.assign(service, {
        projectPath: read('projectPath', new Error('path is down')),
        targets: read('targets', Object.assign(new Error('not found'), { response: { status: 404 } })),
      });
      render(<ReleasesScreen bridge={null} />);
      expect(await screen.findByText('no_environments_here')).toBeTruthy();
    });
  });

  it('a missing secret is a checklist item on Environment, and Provide it stays there on its environment', async () => {
    setUp({
      path: readyPath({
        current: 'environment',
        steps: [
          {
            id: 'environment',
            state: 'blocked',
            reason: '1 thing is missing before a deploy to dev.',
            environment_id: 'e-dev',
            checklist: [
              { code: 'PROFILE_BOUND', text: 'A profile is bound to dev.', done: true },
              {
                code: 'SECRET',
                text: 'The product needs the secret SMTP_PASSWORD in dev.',
                done: false,
                action: { kind: 'provide_secret', label: 'Provide it', key: 'SMTP_PASSWORD', environment_id: 'e-dev' },
              },
            ],
            action: { kind: 'provide_secret', label: 'Provide it', key: 'SMTP_PASSWORD', environment_id: 'e-dev' },
          },
        ],
      }),
    });
    render(<ReleasesScreen bridge={null} />);
    await openStage('environment');
    const missing = await el('[data-path-checklist] [data-check="SECRET"]');
    expect(missing.getAttribute('data-check-done')).toBeNull();
    expect(missing.textContent).toContain('SMTP_PASSWORD');
    fireEvent.click(missing.querySelector('[data-path-action="provide_secret"]') as HTMLElement);
    expect(await el('[data-environment-chosen="dev"] [data-environment-config="dev"]')).toBeTruthy();
    expect(window.location.search).toContain('rel.env=e-dev');
  });

  describe('Deploy to… (#1053)', () => {
    const openDialog = async () => {
      render(<ReleasesScreen bridge={null} />);
      fireEvent.click(await el('[data-deploy-to]'));
      return el('[data-deploy-dialog]');
    };

    it('lists the environments and no Research target without the kit', async () => {
      const dialog = await openDialog();
      expect(dialog.querySelectorAll('[data-deploy-target]').length).toBe(2);
      expect(dialog.querySelector('[data-deploy-target-research]')).toBeNull();
      expect(calls.some((c) => c.name === 'myResearchProjects')).toBe(false);
    });

    it("with the kit offers the caller's Research projects and builds there", async () => {
      setUp({ path: readyPath({ research_kit: true, research: { state: 'signed_in', connection_id: 'c-research' } }) });
      const dialog = await openDialog();
      const research = await waitFor(() => {
        const r = dialog.querySelector('[data-deploy-target-research]');
        if (!r?.querySelector('[data-research-run]')) throw new Error('not yet');
        return r;
      });
      expect(research.querySelector('[data-research-sign-in]')?.getAttribute('data-research-sign-in')).toBe('signed_in');
      await waitFor(() => expect(research.textContent).toContain('GPU'));
      fireEvent.click(research.querySelector('[data-research-run]') as HTMLElement);
      await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
      expect(calls.find((c) => c.name === 'createProjectEnvironment')?.body).toMatchObject({
        kind: 'research',
        connection_id: 'c-research',
        research_project: 'rp',
      });
      expect(calls.find((c) => c.name === 'startBuild')?.body).toEqual({ environment_id: 'e-research', then_deploy: true });
      expect(await waitFor(() => research.querySelector('[data-research-build="research-7"]'))).toBeTruthy();
    });

    it('follows the deploy the build starts itself, and asks for none', async () => {
      setUp({ path: readyPath({ research_kit: true, research: { state: 'signed_in', connection_id: 'c-research' } }) });
      service.build = read('build', {
        build_id: 'research-7',
        where: 'research',
        status: 'passed',
        deploys_to: 'e-research',
        deployment_id: 'd-run',
      });
      service.taskRun = read('taskRun', { progress: 'built', result: {} });
      const dialog = await openDialog();
      const research = await waitFor(() => {
        const r = dialog.querySelector('[data-deploy-target-research]');
        if (!r?.querySelector('[data-research-run]')) throw new Error('not yet');
        return r;
      });
      await waitFor(() => expect(research.textContent).toContain('GPU'));
      fireEvent.click(research.querySelector('[data-research-run]') as HTMLElement);
      const followed = () => calls.some((c) => c.name === 'deployment' && (c.args[0] as { id?: string } | undefined)?.id === 'd-run');
      await waitFor(() => expect(followed()).toBe(true), { timeout: 8000 });
      expect(calls.some((c) => c.name === 'createDeployment')).toBe(false);
    }, 15000);

    it('folds the environments nothing can go to into one line that opens', async () => {
      setUp({ path: readyPath({ research_kit: true, research: { state: 'signed_in', connection_id: 'c-research' } }) });
      const t = (await (service.targets as (p: unknown) => { fetch: () => Promise<ProjectTargets> })({}).fetch());
      service.targets = read('targets', {
        ...t,
        environments: [
          ...t.environments,
          { environment: env({ id: 'e-rs', name: 'research-ml-team', kind: 'research', research_project: 'rp', project_id: 'p1' }), namespace: '' },
        ],
      });
      const dialog = await openDialog();
      const folded = await waitFor(() => {
        const f = dialog.querySelector('[data-deploy-folded]');
        if (!f) throw new Error('not yet');
        return f as HTMLElement;
      });
      expect(folded.getAttribute('data-deploy-folded')).toBe('1');
      expect(folded.textContent).toContain('targets_nothing_to_deploy_one 1');
      expect(dialog.querySelector('[data-deploy-target="e-rs"]')).toBeNull();
      expect(dialog.querySelectorAll('[data-deploy-target]').length).toBe(2);
      fireEvent.click(folded.querySelector('[data-deploy-unfold]') as HTMLElement);
      expect(dialog.querySelector('[data-deploy-target="e-rs"]')?.getAttribute('data-deploy-target-quiet')).toBe('true');
      // The Research target comes before the environments.
      const order = [...dialog.querySelectorAll('[data-deploy-target-research], [data-deploy-environments]')].map((e) =>
        e.hasAttribute('data-deploy-target-research') ? 'research' : 'environments'
      );
      expect(order).toEqual(['research', 'environments']);
    });

    it("reuses the project's Research environment for that Research project, and lists projects with Deployment off last, disabled", async () => {
      setUp({ path: readyPath({ research_kit: true, research: { state: 'signed_in', connection_id: 'c-research' } }) });
      const t = (await (service.targets as (p: unknown) => { fetch: () => Promise<ProjectTargets> })({}).fetch());
      service.targets = read('targets', {
        ...t,
        environments: [
          ...t.environments,
          {
            environment: env({
              id: 'e-rs',
              name: 'research-ml-team',
              kind: 'research',
              connection_id: 'c-research',
              research_project: 'rp',
              research_hardware: null,
              project_id: 'p1',
            }),
            namespace: '',
          },
        ],
      });
      service.myResearchProjects = read('myResearchProjects', {
        connection_id: 'c-research',
        items: [
          { id: 'off', name: 'Graph gear', deployment_enabled: false },
          { id: 'rp', name: 'ML team', deployment_enabled: true },
        ],
        total: 2,
      });
      const dialog = await openDialog();
      const research = await waitFor(() => {
        const r = dialog.querySelector('[data-deploy-target-research]');
        if (!r?.querySelector('[data-research-run]')) throw new Error('not yet');
        return r;
      });
      const options = [...research.querySelectorAll('select[aria-label="research_project"] option')] as HTMLOptionElement[];
      expect(options.map((o) => o.value)).toEqual(['rp', 'off']);
      expect(options[1].disabled).toBe(true);
      expect(options[1].textContent).toContain('research_deployment_off_short');
      expect(research.querySelector('[data-research-deployment-off]')).toBeNull();
      fireEvent.click(research.querySelector('[data-research-run]') as HTMLElement);
      await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
      expect(calls.some((c) => c.name === 'createProjectEnvironment')).toBe(false);
      expect(calls.find((c) => c.name === 'startBuild')?.body).toEqual({ environment_id: 'e-rs', then_deploy: true });
      // The bar starts at the first step, the log under it.
      expect(research.querySelector('[data-research-progress]')?.getAttribute('data-research-progress')).toBe('prepare');
      expect(research.querySelector('[data-research-build-log]')).toBeTruthy();
    });

    it('asks to sign in when the Research sign-in ran out', async () => {
      setUp({ path: readyPath({ research_kit: true, research: { state: 'expired', days_left: 0 } }) });
      const dialog = await openDialog();
      const research = await waitFor(() => {
        const r = dialog.querySelector('[data-deploy-target-research]');
        if (!r) throw new Error('not yet');
        return r as HTMLElement;
      });
      expect(research.querySelector('[data-research-sign-in]')?.getAttribute('data-research-sign-in')).toBe('expired');
      expect(research.querySelector('[data-research-run]')).toBeNull();
      expect(calls.some((c) => c.name === 'myResearchProjects')).toBe(false);
    });
  });

  describe('a deploy the address names (#1054)', () => {
    afterEach(() => window.history.replaceState(null, '', '/'));

    it('opens that deploy with its cause and log, as the Inbox links it', async () => {
      const id = '0b1f5c2a-6f0e-4d7e-9a43-2f5e8c1d9b10';
      setUp();
      service.deployment = read(
        'deployment',
        deployment({
          id,
          state: 'failed',
          research: true,
          outcome: 'the Constructor Research connection cannot be used: invalid_grant',
          cause: {
            code: 'RESEARCH_SIGN_IN_EXPIRED',
            summary: 'Your sign-in ran out.',
            lines: ['invalid_grant'],
            actions: [{ kind: 'sign_in', label: 'Sign in again' }],
          },
        })
      );
      window.history.replaceState(null, '', `/?screen=releases;org=o1;project=p1&deployment=${id}`);
      render(<ReleasesScreen bridge={null} />);
      const detail = await waitFor(() => {
        const d = document.querySelector(`[data-deployment-detail="${id}"] [data-failure-cause]`);
        if (!d) throw new Error('not yet');
        return d;
      });
      expect(detail.getAttribute('data-failure-cause')).toBe('RESEARCH_SIGN_IN_EXPIRED');
      expect(calls.find((c) => c.name === 'deployment')?.args).toEqual([{ projectId: 'p1', id }]);
      fireEvent.click(detail.querySelector('[data-path-action="sign_in"]') as HTMLElement);
      expect(openScreen).toHaveBeenCalledWith(null, '/connections');
    });
  });

  describe('where each environment runs', () => {
    const researchEnv = {
      environment: env({
        id: 'e-research',
        name: 'research-ml',
        kind: 'research',
        connection_id: 'c-research',
        research_project: 'rp',
        research_hardware: 'gpu',
        project_id: 'p1',
      }),
      namespace: 'shop-research-ml',
    };
    const kit = { research_kit: true, research: { state: 'signed_in' as const, connection_id: 'c-research' } };
    const rows = (root: ParentNode) => [...root.querySelectorAll('[data-ladder-row]')].map((r) => r.getAttribute('data-ladder-row'));
    const rowOf = (name: string) => document.querySelector(`[data-ladder-row="${name}"]`)?.closest('tr') as HTMLElement;

    it('lists every environment on the shared grid, Kubernetes first, each with where it runs', async () => {
      setUp({ path: readyPath(kit), extraEnvironments: [researchEnv] });
      render(<ReleasesScreen bridge={null} />);
      const envs = await openStage('environment');
      await waitFor(() => expect(rows(envs)).toEqual(['dev', 'prod', 'research-ml']));
      const dev = rowOf('dev');
      expect(dev.querySelector('[data-environment-kind]')?.getAttribute('data-environment-kind')).toBe('kubernetes');
      await waitFor(() => expect(rowOf('dev').querySelector('[data-environment-target="kubernetes"]')?.textContent).toContain('Acme cluster'));
      expect(rowOf('dev').textContent).toContain('shop-dev');
      const research = rowOf('research-ml');
      expect(research.querySelector('[data-environment-kind]')?.getAttribute('data-environment-kind')).toBe('research');
      // studio-2 has a chart and no Research images: the Research row says so.
      expect(research.querySelector('[data-ladder-fit]')?.getAttribute('data-ladder-fit')).toBe('research_only');
      await waitFor(() => expect(rowOf('research-ml').querySelector('[data-environment-target="research"]')?.textContent).toContain('ML team'));
      await waitFor(() => expect(rowOf('research-ml').querySelector('[data-environment-target="research"]')?.textContent).toContain('GPU'));
      expect(rowOf('research-ml').textContent).toContain('Research account');
      // The search narrows the list; a row's click chooses it.
      fireEvent.change(screen.getByPlaceholderText('search_environments'), { target: { value: 'research' } });
      await waitFor(() => expect(rows(envs)).toEqual(['research-ml']));
      fireEvent.click(rowOf('research-ml'));
      await waitFor(() => expect(window.location.search).toContain('rel.env=e-research'));
      expect(await el('[data-environment-chosen="research-ml"] [data-ladder-detail="research-ml"]')).toBeTruthy();
    });

    it('says how to get a Research environment when the kit applies and there is none', async () => {
      setUp({ path: readyPath(kit) });
      render(<ReleasesScreen bridge={null} />);
      await openStage('environment');
      expect((await el('[data-releases-empty="research"]')).textContent).toContain('group_research_empty');
    });

    it('without the kit says nothing of Research', async () => {
      render(<ReleasesScreen bridge={null} />);
      const envs = await openStage('environment');
      await waitFor(() => expect(rows(envs)).toEqual(['dev', 'prod']));
      expect(document.querySelector('[data-releases-empty="research"]')).toBeNull();
    });

    it('without a product says why and leaves Choose and Build and run waiting', async () => {
      setUp({
        path: readyPath({
          ...kit,
          current: 'product',
          steps: [
            { id: 'product', state: 'next', reason: 'No product.', checklist: [], action: { kind: 'open_product', label: '' } },
          ],
        }),
      });
      render(<ReleasesScreen bridge={null} />);
      const line = await el('[data-releases-no-product]');
      expect(line.textContent).toContain('no_product_actions');
      await waitFor(() => expect(document.querySelector('[data-stage="build"]')?.getAttribute('data-stage-state')).toBe('blocked'));
      expect(document.querySelector('[data-release-stage]')?.getAttribute('data-release-stage')).toBe('build');
      expect(((await el('[data-research-open]')) as HTMLButtonElement).disabled).toBe(true);
      await openStage('environment');
      const choose = (await el('[data-ladder-choose]')) as HTMLButtonElement;
      expect(choose.disabled).toBe(true);
      expect(choose.title).toBe('no_product_short');
      fireEvent.click(line.querySelector('[data-path-action="open_product"]') as HTMLElement);
      expect(openScreen).toHaveBeenCalledWith(null, '/product');
    });

    it('says what Builds and History will hold when there is nothing yet', async () => {
      setUp({ deployments: [], noBuilds: true });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      await waitFor(() => expect(document.querySelector('[data-releases-empty="builds"]')?.textContent).toContain('builds_empty'));
      await openStage('deploy');
      expect((await el('[data-releases-empty="history"]')).textContent).toContain('history_empty');
    });
  });

  describe('Build plan (ADR-0089)', () => {
    const shop = {
      id: 'acme/storefront:apps/shop',
      repository: 'acme/storefront',
      dir: 'apps/shop',
      recipe: 'static-web',
      supported: true,
      confidence: 'high',
      included: true,
      evidence: [{ path: 'apps/shop/vite.config.ts', says: 'a Vite app' }],
      questions: [{ key: 'VITE_API_URL', kind: 'build_arg', prompt: 'VITE_API_URL, which the build reads', required: false }],
      notes: [],
      filter: '@acme/shop',
      toolchain: [{ tool: 'Node', version: '24.22.2' }, { tool: 'pnpm', version: '10.30.2' }],
      steps: ['Take Node 24.22.2 and pnpm 10.30.2 (corepack).', 'Build @acme/shop and what it depends on.'],
      output: { kind: 'static-bundle-image', image: 'shop' },
      consumers: [{ path: 'docker-compose.yml', says: 'a compose file builds or runs it' }],
      dockerfile: 'apps/shop/Dockerfile',
      context: '.',
      generated: { recipe: 'static-web', dockerfile: 'FROM node:24.22.2-bookworm-slim AS build\n', edited: false },
      build_args: {},
      web: { port: 8080, health_path: '/healthz', run_as_user: 101 },
    };
    const worker = {
      ...shop,
      id: 'acme/tools:gateway',
      repository: 'acme/tools',
      dir: 'gateway',
      recipe: 'go-service',
      supported: false,
      included: false,
      reason: 'Studio does not generate a build for a Go service yet.',
      questions: [],
      toolchain: [],
      steps: [],
      output: { kind: 'none', image: null },
      consumers: [],
      generated: null,
      dockerfile: null,
    };
    const view = {
      parts: [shop, worker],
      configuration: {},
      stale_parts: [],
      open_questions: [],
      image_reference: '{registry}/{project}/{image}:sha-{commit12}',
      notes: [],
    };

    it('shows what is built from each repository and where it goes, with no environment chosen', async () => {
      service.buildSetup = read('buildSetup', view);
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const plan = await el('[data-build-plan-part="acme/storefront:apps/shop"]');
      expect(calls.find((c) => c.name === 'buildSetup')?.args[0]).toEqual({ projectId: 'p1' });
      expect(plan.getAttribute('data-build-plan-recipe')).toBe('static-web');
      expect(plan.textContent).toContain('build_plan_recipe_static_web');
      expect(plan.textContent).toContain('--filter @acme/shop');
      expect(plan.textContent).toContain('Node 24.22.2, pnpm 10.30.2');
      expect(plan.querySelector('[data-build-plan-output]')?.textContent).toContain('{registry}/{project}/shop:sha-{commit12}');
      expect(plan.querySelector('[data-build-plan-consumers]')?.textContent).toContain('docker-compose.yml');
      // The generated Dockerfile opens on demand.
      expect(plan.querySelector('[data-build-plan-dockerfile]')).toBeNull();
      fireEvent.click(plan.querySelector('[data-build-plan-dockerfile-toggle]') as HTMLElement);
      expect((await el('[data-build-plan-dockerfile]') as HTMLTextAreaElement).value).toContain('FROM node:24.22.2');
      // A part Studio cannot build says why and cannot be included.
      const go = await el('[data-build-plan-part="acme/tools:gateway"]');
      expect(go.querySelector('[data-build-plan-reason]')?.textContent).toContain('Go service');
      // Where builds run and publish: not chosen yet.
      const config = await el('[data-build-plan-configuration]');
      expect((config.querySelector('[data-build-plan-build-on]') as HTMLSelectElement).value).toBe('');
      expect((config.querySelector('[data-build-plan-publish-to]') as HTMLSelectElement).value).toBe('');
      expect(document.querySelector('[data-build-plan-save]')).toBeNull();
    });

    it('saves the configuration apart from the plan: build on, publish to, an answer', async () => {
      service.buildSetup = read('buildSetup', view);
      service.saveBuildConfiguration = write('saveBuildConfiguration', {
        ...view,
        configuration: { build_on: { kind: 'ci' }, parts: [{ id: shop.id, build_args: { VITE_API_URL: 'https://api.acme.example' } }] },
      });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const config = await el('[data-build-plan-configuration]');
      fireEvent.change(config.querySelector('[data-build-plan-build-on]') as HTMLSelectElement, { target: { value: 'ci' } });
      const question = await el('[data-build-plan-question="VITE_API_URL"] input');
      fireEvent.change(question, { target: { value: 'https://api.acme.example' } });
      fireEvent.click(await el('[data-build-plan-save]'));
      await waitFor(() => expect(calls.find((c) => c.name === 'saveBuildConfiguration')).toBeTruthy());
      const saved = calls.find((c) => c.name === 'saveBuildConfiguration')!;
      expect(saved.args).toEqual(['p1']);
      expect(saved.body).toEqual({
        build_on: { kind: 'ci' },
        parts: [{ id: shop.id, build_args: { VITE_API_URL: 'https://api.acme.example' } }],
      });
      await waitFor(() => expect(document.querySelector('[data-build-plan-save]')).toBeNull());
    });

    it('keeps a change made while a save is under way', async () => {
      service.buildSetup = read('buildSetup', view);
      let answer: (v: unknown) => void = () => {};
      service.saveBuildConfiguration = (...args: unknown[]) => ({
        fetch: (body?: unknown) => {
          calls.push({ name: 'saveBuildConfiguration', args, body });
          return new Promise((resolve) => {
            answer = resolve;
          });
        },
      });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const buildOn = (await el('[data-build-plan-build-on]')) as HTMLSelectElement;
      fireEvent.change(buildOn, { target: { value: 'ci' } });
      fireEvent.click(await el('[data-build-plan-save]'));
      await waitFor(() => expect(calls.find((c) => c.name === 'saveBuildConfiguration')).toBeTruthy());
      const question = (await el('[data-build-plan-question="VITE_API_URL"] input')) as HTMLInputElement;
      fireEvent.change(question, { target: { value: 'https://api.acme.example' } });
      answer({ ...view, configuration: { build_on: { kind: 'ci' } } });
      await waitFor(() => expect((document.querySelector('[data-build-plan-save]') as HTMLButtonElement | null)?.disabled).toBe(false));
      expect(question.value).toBe('https://api.acme.example');
      expect(buildOn.value).toBe('ci');
    });

    it('says the plan could not be read', async () => {
      service.buildSetup = read('buildSetup', new Error('the checkout is not synced'));
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const card = await el('[data-build-plan]');
      await waitFor(() => expect(card.textContent).toContain('build_plan_unavailable'));
      expect(document.querySelector('[data-build-plan-part]')).toBeNull();
    });

    it('shows a refused save as the server says it and keeps the draft; Cancel goes back to what is saved', async () => {
      service.buildSetup = read('buildSetup', view);
      service.saveBuildConfiguration = write('saveBuildConfiguration', new Error('environment dev does not take this project'));
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const select = (await el('[data-build-plan-build-on]')) as HTMLSelectElement;
      fireEvent.change(select, { target: { value: 'ci' } });
      fireEvent.click(await el('[data-build-plan-save]'));
      await waitFor(() => expect((document.querySelector('[data-build-plan]') as HTMLElement).textContent).toContain('does not take this project'));
      expect(select.value).toBe('ci');
      expect((document.querySelector('[data-build-plan-save]') as HTMLButtonElement).disabled).toBe(false);
      fireEvent.click(await el('[data-build-plan-cancel]'));
      expect(select.value).toBe('');
      expect(document.querySelector('[data-build-plan-save]')).toBeNull();
      expect((document.querySelector('[data-build-plan]') as HTMLElement).textContent).not.toContain('does not take this project');
    });

    it('leaves a part out and counts it so before saving; a part Studio cannot build cannot be ticked', async () => {
      service.buildSetup = read('buildSetup', view);
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const counts = await el('[data-build-plan-counts]');
      expect(counts.textContent).toContain('"included":1');
      const shopBox = await el(`[data-build-plan-include="${shop.id}"]`);
      const goBox = await el(`[data-build-plan-include="${worker.id}"]`);
      expect(goBox.getAttribute('aria-disabled')).toBe('true');
      expect(goBox.getAttribute('aria-checked')).toBe('false');
      // Each checkbox is named after its part.
      expect(shopBox.getAttribute('aria-label')).not.toBe(goBox.getAttribute('aria-label'));
      fireEvent.click(shopBox.closest('label')!.querySelector('b')!);
      await waitFor(() => expect(shopBox.getAttribute('aria-checked')).toBe('false'));
      expect(await el('[data-build-plan-save]')).toBeTruthy();
      // The badge counts as the draft has it, before saving.
      expect(counts.textContent).toContain('"included":0');
    });

    it('offers only cluster environments, and shows a saved environment it no longer sees as such', async () => {
      setUp({
        extraEnvironments: [
          { environment: env({ id: 'e-research', name: 'research-ml', kind: 'research', research_project: 'rp', project_id: 'p1' }), namespace: 'shop' },
        ],
      });
      service.buildSetup = read('buildSetup', { ...view, configuration: { build_on: { kind: 'environment', environment_id: 'gone' } } });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const buildOn = (await el('[data-build-plan-build-on]')) as HTMLSelectElement;
      await waitFor(() => expect(buildOn.value).toBe('environment:gone'));
      const values = Array.from(buildOn.options).map((o) => o.value);
      expect(values).toContain('environment:e-dev');
      expect(values).not.toContain('environment:e-research');
      const publish = (await el('[data-build-plan-publish-to]')) as HTMLSelectElement;
      expect(Array.from(publish.options).map((o) => o.value)).not.toContain('environment:e-research');
      expect(document.querySelector('[data-build-plan-save]')).toBeNull();
    });

    it('lists stale choices and drops them', async () => {
      service.buildSetup = read('buildSetup', {
        ...view,
        configuration: { parts: [{ id: 'acme/gone:apps/old', exclude: true }] },
        stale_parts: ['acme/gone:apps/old'],
      });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const stale = await el('[data-build-plan-stale]');
      expect(stale.textContent).toContain('build_plan_stale');
      fireEvent.click(await el('[data-build-plan-stale-drop]'));
      expect(await el('[data-build-plan-save]')).toBeTruthy();
      expect(document.querySelector('[data-build-plan-stale-drop]')).toBeNull();
    });

    it('shows a saved Dockerfile edit and resets it to the one Studio generated', async () => {
      const edited = {
        ...shop,
        generated: { recipe: 'static-web', dockerfile: 'FROM mine\n', edited: true, studio_dockerfile: 'FROM node:24.22.2-bookworm-slim AS build\n' },
      };
      service.buildSetup = read('buildSetup', { ...view, parts: [edited, worker], configuration: { parts: [{ id: shop.id, dockerfile: 'FROM mine\n' }] } });
      service.saveBuildConfiguration = write('saveBuildConfiguration', view);
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      fireEvent.click(await el(`[data-build-plan-dockerfile-toggle="${shop.id}"]`));
      const area = (await el('[data-build-plan-dockerfile]')) as HTMLTextAreaElement;
      expect(area.value).toBe('FROM mine\n');
      // An emptied field stays empty: the server's refusal says why.
      fireEvent.change(area, { target: { value: '' } });
      expect(area.value).toBe('');
      fireEvent.click(await el(`[data-build-plan-dockerfile-reset="${shop.id}"]`));
      await waitFor(() => expect(area.value).toContain('FROM node:24.22.2'));
      fireEvent.click(await el('[data-build-plan-save]'));
      await waitFor(() => expect(calls.find((c) => c.name === 'saveBuildConfiguration')).toBeTruthy());
      expect(calls.find((c) => c.name === 'saveBuildConfiguration')!.body).toEqual({ parts: [] });
    });
  });

  describe('Build setup', () => {
    const own = {
      kind: 'own',
      images: [
        {
          app: 'preview',
          name: 'learn-preview',
          dockerfile: 'deploy/glasshouse/Dockerfile',
          context: '.',
          build_args: { APP: 'learner-app' },
        },
      ],
      chart: 'deploy/glasshouse/chart',
      cache: { size: '20Gi', storage_class: 'cinder-postgres' },
    };
    const type = (input: Element, value: string) => fireEvent.change(input, { target: { value } });

    it('says a project builds from product.gdl on gears, and saves an own build filled from the repository file', async () => {
      service.projectBuildFile = read('projectBuildFile', own);
      service.saveProjectBuild = write('saveProjectBuild', { ...own, images: [{ ...own.images[0], context: '.' }] });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const card = await el('[data-build-setup="gears"]');
      await waitFor(() => expect(card.textContent).toMatch(/build_setup_(gears|none)_about/));
      fireEvent.click(card.querySelector('[data-build-setup-edit]') as HTMLElement);
      // An empty form names what is missing before anything is sent.
      fireEvent.click(await el('[data-build-setup-save]'));
      expect(card.textContent).toContain('build_setup_need_app');
      expect(calls.some((c) => c.name === 'saveProjectBuild')).toBe(false);
      // Filled from the repository's file, at the path offered.
      fireEvent.click(await el('[data-build-setup-fill]'));
      await waitFor(() =>
        expect(calls.find((c) => c.name === 'projectBuildFile')?.args[0]).toEqual({
          projectId: 'p1',
          path: 'deploy/glasshouse/studio/project-build.json',
        })
      );
      await waitFor(() => expect((screen.getByDisplayValue('learn-preview') as HTMLInputElement).value).toBe('learn-preview'));
      // A build arg is added as a row.
      fireEvent.click(card.querySelector('[data-build-arg-add]') as HTMLElement);
      const row = await el('[data-build-arg="1"]');
      const [name, value] = row.querySelectorAll('input');
      type(name, 'run_tests');
      type(value, '0');
      // Read again after the save (the screen's next round), the server answers what was saved.
      service.projectBuild = read('projectBuild', { ...own, images: [{ ...own.images[0], context: '.' }] });
      fireEvent.click(await el('[data-build-setup-save]'));
      await waitFor(() => expect(calls.find((c) => c.name === 'saveProjectBuild')).toBeTruthy());
      const saved = calls.find((c) => c.name === 'saveProjectBuild')!;
      expect(saved.args).toEqual(['p1']);
      expect(saved.body).toMatchObject({
        kind: 'own',
        chart: 'deploy/glasshouse/chart',
        cache: { size: '20Gi', storage_class: 'cinder-postgres' },
        images: [{ app: 'preview', name: 'learn-preview', build_args: { APP: 'learner-app', RUN_TESTS: '0' } }],
      });
      await waitFor(() => expect(document.querySelector('[data-build-setup="own"]')).toBeTruthy());
      expect((await el('[data-build-setup-image="preview"]')).textContent).toContain('APP=learner-app');
    });

    it("reads the repository's Dockerfile, asks only SITE_ORIGIN and saves the whole build", async () => {
      const showcase = {
        build: {
          kind: 'own',
          images: [{ app: 'site', name: 'frontx-showcase', dockerfile: 'Dockerfile', context: '.', build_args: {} }],
          chart: null,
          web: { port: 8080, health_path: '/', writable_paths: [], run_as_user: 10001, read_only_root_filesystem: false },
          cache: null,
        },
        required_args: [
          {
            name: 'SITE_ORIGIN',
            comment: 'SITE_ORIGIN is required: docker build --build-arg SITE_ORIGIN=https://<domain>[/<sub-path>] .',
            enforced: true,
          },
        ],
        dockerfiles: [{ path: 'Dockerfile', stages: ['build'], port: 8080, user: 'site', run_as_user: 10001, health_path: '/' }],
        notes: [],
      };
      service.projectBuildDetected = read('projectBuildDetected', showcase);
      service.saveProjectBuild = write('saveProjectBuild', { ...showcase.build, images: [{ ...showcase.build.images[0], build_args: { SITE_ORIGIN: 'https://site.example.org' } }] });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const card = await el('[data-build-setup="gears"]');
      fireEvent.click(card.querySelector('[data-build-setup-edit]') as HTMLElement);
      const summary = await el('[data-build-setup-summary]');
      expect(calls.find((c) => c.name === 'projectBuildDetected')?.args[0]).toEqual({ projectId: 'p1' });
      expect(summary.textContent).toContain('Dockerfile');
      expect(summary.textContent).toContain('frontx-showcase');
      expect(summary.textContent).toContain('build_setup_read_user_line');
      expect(summary.textContent).toContain('build_setup_read_chart_default');
      // Only SITE_ORIGIN is asked, with what the Dockerfile says of it; the full form stays folded.
      const asked = summary.querySelectorAll('[data-build-setup-arg-input]');
      expect([...asked].map((a) => a.getAttribute('data-build-setup-arg-input'))).toEqual(['SITE_ORIGIN']);
      expect(asked[0].textContent).toContain('SITE_ORIGIN is required');
      expect(card.querySelector('[data-build-setup-form]')).toBeNull();
      // Blank, it is not sent.
      fireEvent.click(await el('[data-build-setup-save]'));
      expect(card.textContent).toContain('build_setup_need_arg');
      expect(calls.some((c) => c.name === 'saveProjectBuild')).toBe(false);
      type(asked[0].querySelector('input') as HTMLInputElement, 'https://site.example.org');
      fireEvent.click(await el('[data-build-setup-save]'));
      await waitFor(() => expect(calls.find((c) => c.name === 'saveProjectBuild')).toBeTruthy());
      expect(calls.find((c) => c.name === 'saveProjectBuild')!.body).toEqual({
        kind: 'own',
        images: [
          {
            app: 'site',
            name: 'frontx-showcase',
            dockerfile: 'Dockerfile',
            context: '.',
            build_args: { SITE_ORIGIN: 'https://site.example.org' },
            target: null,
          },
        ],
        chart: null,
        web: { port: 8080, health_path: '/', writable_paths: [], run_as_user: 10001, read_only_root_filesystem: false },
        cache: null,
      });
    });

    it("prefills an address arg from an environment's host and keeps every setting under Advanced", async () => {
      service.targets = read('targets', {
        organization_id: 'o1',
        project_name: 'Shop',
        environments: [{ environment: env({}), namespace: 'shop-dev' }],
        bindings: [{ profile: 'prod', environment_id: 'e-dev', values: { host: 'shop.example.org' } }],
        secrets: [],
      });
      service.projectBuildDetected = read('projectBuildDetected', {
        build: {
          kind: 'own',
          images: [{ app: 'site', name: 'shop', dockerfile: 'Dockerfile', context: '.', build_args: {} }],
          chart: null,
          web: { port: 8080, health_path: '/' },
        },
        required_args: [{ name: 'SITE_ORIGIN', comment: null, enforced: true }],
        dockerfiles: [{ path: 'Dockerfile' }],
        notes: [],
      });
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const card = await el('[data-build-setup="gears"]');
      fireEvent.click(card.querySelector('[data-build-setup-edit]') as HTMLElement);
      const input = (await el('[data-build-setup-arg-input="SITE_ORIGIN"] input')) as HTMLInputElement;
      expect(input.value).toBe('https://shop.example.org');
      fireEvent.click(await el('[data-build-setup-advanced]'));
      await el('[data-build-setup-form]');
      expect(card.querySelector('[data-build-setup-fill]')).toBeTruthy();
      expect((screen.getByDisplayValue('SITE_ORIGIN') as HTMLInputElement).value).toBe('SITE_ORIGIN');
    });

    it("shows the server's refusal inline and goes back to gears", async () => {
      service.projectBuild = read('projectBuild', own);
      render(<ReleasesScreen bridge={null} />);
      await openStage('build');
      const card = await el('[data-build-setup="own"]');
      await waitFor(() => expect(card.textContent).toContain('deploy/glasshouse/chart'));
      expect(card.textContent).toContain('20Gi');
      service.saveProjectBuild = write('saveProjectBuild', new Error("'Preview' is not a values key"));
      fireEvent.click(card.querySelector('[data-build-setup-edit]') as HTMLElement);
      fireEvent.click(await el('[data-build-setup-save]'));
      await waitFor(() => expect(card.textContent).toContain("'Preview' is not a values key"));
      fireEvent.click(screen.getByText('cancel'));
      service.saveProjectBuild = write('saveProjectBuild', { kind: 'gears', images: [] });
      fireEvent.click(await el('[data-build-setup-gears]'));
      fireEvent.click(await el('[data-confirm]'));
      await waitFor(() => expect(calls.filter((c) => c.name === 'saveProjectBuild').at(-1)?.body).toEqual({ kind: 'gears' }));
      await el('[data-build-setup="gears"]');
    });
  });
});

describe('ReleasesScreen › Build in an environment', () => {
  beforeEach(() => {
    scope.project = 'p1';
    window.history.replaceState(null, '', '/');
    setUp();
  });
  afterEach(() => {
    vi.clearAllMocks();
    window.history.replaceState(null, '', '/');
  });

  it('builds the branch last pushed from the IDE, offering the others newest first', async () => {
    render(<ReleasesScreen bridge={null} />);
    await openStage('build');
    const picker = (await el('[data-build-ref]')) as HTMLSelectElement;
    expect(picker.tagName).toBe('SELECT');
    await waitFor(() => expect(picker.value).toBe('feature/form'));
    const options = [...document.querySelectorAll('[data-build-ref-option]')];
    expect(options.map((o) => o.getAttribute('value'))).toEqual(['feature/form', 'main']);
    // Each line: the name (the base marked), its short commit and its subject.
    expect(options.map((o) => o.textContent)).toEqual(['feature/form · abcdef1 · Fix the form', 'main (build_ref_base) · 1234567']);
    expect(document.querySelector('[data-build-ref-other]')).toBeTruthy();
    expect(document.querySelector('[data-build-ref-text]')).toBeNull();
    fireEvent.click(await el('[data-cluster-build]'));
    await startFromDialog();
    await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
    expect(calls.find((c) => c.name === 'startBuild')?.body).toEqual({ environment_id: 'e-dev', ref: 'feature/form' });
    expect((await el('[data-deploy-notice]')).textContent).toContain('cluster_build_started_ref');
  });

  it('names no ref for the base branch, and takes a tag typed under "Other ref"', async () => {
    render(<ReleasesScreen bridge={null} />);
    await openStage('build');
    const picker = (await el('[data-build-ref]')) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe('feature/form'));
    fireEvent.change(picker, { target: { value: 'main' } });
    fireEvent.click(await el('[data-cluster-build]'));
    await startFromDialog();
    await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
    expect(calls.find((c) => c.name === 'startBuild')?.body).toEqual({ environment_id: 'e-dev' });

    calls.length = 0;
    fireEvent.change(picker, { target: { value: OTHER_REF } });
    const typed = (await el('[data-build-ref-text]')) as HTMLInputElement;
    expect(typed.value).toBe('');
    fireEvent.change(typed, { target: { value: 'v1.2.0' } });
    await waitFor(() => expect((document.querySelector('[data-cluster-build]') as HTMLButtonElement).disabled).toBe(false));
    expect(picker.value).toBe(OTHER_REF);
    fireEvent.click(await el('[data-cluster-build]'));
    await startFromDialog();
    await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
    expect(calls.find((c) => c.name === 'startBuild')?.body).toEqual({ environment_id: 'e-dev', ref: 'v1.2.0' });

    // Back to a branch: the field goes.
    fireEvent.change(picker, { target: { value: 'feature/form' } });
    await waitFor(() => expect(document.querySelector('[data-build-ref-text]')).toBeNull());
  });

  it('will not build what is no ref', async () => {
    render(<ReleasesScreen bridge={null} />);
    await openStage('build');
    const picker = (await el('[data-build-ref]')) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe('feature/form'));
    fireEvent.change(picker, { target: { value: OTHER_REF } });
    fireEvent.change(await el('[data-build-ref-text]'), { target: { value: 'not a ref' } });
    expect(await el('[data-build-ref-invalid]')).toBeTruthy();
    expect((document.querySelector('[data-cluster-build]') as HTMLButtonElement).disabled).toBe(true);
  });

  it('fetches the branches from the provider on refresh and offers the one just pushed', async () => {
    render(<ReleasesScreen bridge={null} />);
    await openStage('build');
    const picker = (await el('[data-build-ref]')) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe('feature/form'));
    expect(calls.filter((c) => c.name === 'buildRefs').every((c) => !(c.args[0] as { fetch?: boolean }).fetch)).toBe(true);

    service.buildRefs = read('buildRefs', {
      repository: 'acme/shop',
      base_branch: 'main',
      suggested: 'test-red-branch',
      synced: true,
      total: 3,
      items: [
        { name: 'test-red-branch', commit: 'feedface00000000', committed_at: '2026-12-03T10:00:00Z', subject: 'Make it red' },
        { name: 'feature/form', commit: 'abcdef1234567890', committed_at: '2026-12-02T10:00:00Z', subject: 'Fix the form' },
        { name: 'main', commit: '1234567abcdef', committed_at: '2026-12-01T10:00:00Z', subject: null },
      ],
    });
    fireEvent.click(await el('[data-build-ref-refresh]'));
    await waitFor(() => expect(picker.value).toBe('test-red-branch'));
    expect(calls.filter((c) => c.name === 'buildRefs').at(-1)?.args[0]).toEqual({ projectId: 'p1', fetch: true });
    expect(document.querySelector('[data-build-ref-option="test-red-branch"]')?.textContent).toBe('test-red-branch · feedfac · Make it red');
  });

  it('says when the branches could not be fetched, and keeps the list it had', async () => {
    render(<ReleasesScreen bridge={null} />);
    await openStage('build');
    const picker = (await el('[data-build-ref]')) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe('feature/form'));
    service.buildRefs = read('buildRefs', {
      repository: 'acme/shop',
      base_branch: 'main',
      suggested: 'feature/form',
      synced: true,
      total: 2,
      fetch_warning: 'the branches of acme/shop could not be fetched (denied)',
      items: [
        { name: 'feature/form', commit: 'abcdef1234567890', committed_at: '2026-12-02T10:00:00Z', subject: 'Fix the form' },
        { name: 'main', commit: '1234567abcdef', committed_at: '2026-12-01T10:00:00Z', subject: null },
      ],
    });
    fireEvent.click(await el('[data-build-ref-refresh]'));
    const warning = await el('[data-build-ref-fetch-warning]');
    expect(warning.textContent).toBe('build_ref_fetch_warning');
    expect(warning.getAttribute('title')).toContain('(denied)');
    expect(picker.value).toBe('feature/form');

    service.buildRefs = read('buildRefs', new Error('offline'));
    fireEvent.click(await el('[data-build-ref-refresh]'));
    expect((await el('[data-build-ref-refresh-failed]')).textContent).toBe('build_ref_refresh_failed');
    expect(picker.value).toBe('feature/form');
  });

  it('shows the ref a Studio build took in the builds list', async () => {
    setUp({
      extraBuilds: [
        buildNode('n4', {
          build_id: 'studio-4',
          where: 'studio',
          status: 'passed',
          product: 'shop',
          commit: 'abcdef1234567890',
          short_sha: 'abcdef1',
          git_ref: 'feature/form',
          environment: 'dev',
          started_at: '2026-11-10T09:00:00Z',
        }),
      ],
    });
    render(<ReleasesScreen bridge={null} />);
    await openStage('build');
    const cell = await el('[data-build-took-ref="feature/form"]');
    expect(cell.textContent).toContain('abcdef1');
    expect(cell.textContent).toContain('feature/form');
  });
});

describe('ReleasesScreen › the build dialog (#1052)', () => {
  const npmrc = { key: 'NPMRC', used_by: ['web.npmrc'], set: false };
  const nuget = { key: 'NUGET_CONFIG', used_by: ['api.nuget.config'], set: true };
  const image = { app: 'web', name: 'web', repository: 'vendor/frontend', dockerfile: 'Dockerfile', context: '.', target: 'web', generated: null };
  beforeEach(() => {
    scope.project = 'p1';
    window.history.replaceState(null, '', '/');
  });
  afterEach(() => {
    vi.clearAllMocks();
    window.history.replaceState(null, '', '/');
  });

  const openDialog = async () => {
    render(<ReleasesScreen bridge={null} />);
    await openStage('build');
    const picker = (await el('[data-build-ref]')) as HTMLSelectElement;
    await waitFor(() => expect(picker.value).toBe('feature/form'));
    fireEvent.click(await el('[data-cluster-build]'));
    return el('[data-build-dialog-plan]');
  };

  it('shows the plan first and starts nothing until asked', async () => {
    setUp({ plan: { images: [image], build_secrets: [nuget] } });
    await openDialog();
    expect(calls.find((c) => c.name === 'buildPlan')?.body).toEqual({ environment_id: 'e-dev', ref: 'feature/form' });
    expect((await el('[data-build-dialog-image="web"]')).textContent).toContain('vendor/frontend: Dockerfile');
    expect((await el('[data-build-dialog-image="web"]')).textContent).toContain('→ web');
    expect((await el('[data-build-dialog-secret="NUGET_CONFIG"]')).textContent).toContain('build_dialog_set');
    // No history of a timed build here: no estimate.
    expect(document.querySelector('[data-build-dialog-estimate]')).toBeNull();
    expect(calls.some((c) => c.name === 'startBuild')).toBe(false);
  });

  it('asks only for the missing secret, sets it, then builds', async () => {
    setUp({
      plan: {
        build_secrets: [npmrc, nuget],
        refusal: { code: 'BUILD_SECRET_NOT_SET', message: 'environment dev does not set NPMRC' },
      },
    });
    await openDialog();
    expect((await el('[data-build-dialog-secret="NPMRC"]')).textContent).toContain('build_dialog_missing');
    // The set secret is listed, never asked for.
    expect(document.querySelector('[data-build-dialog-ask-secret="NPMRC"]')).toBeTruthy();
    expect(document.querySelector('[data-build-dialog-ask-secret="NUGET_CONFIG"]')).toBeNull();
    const start = (await el('[data-build-dialog-start]')) as HTMLButtonElement;
    expect(start.disabled).toBe(true);
    const value = document.querySelector('[data-build-dialog-ask-secret="NPMRC"] textarea') as HTMLTextAreaElement;
    fireEvent.change(value, { target: { value: '//registry.example/:_authToken=t0k3n' } });
    await waitFor(() => expect(start.disabled).toBe(false));
    fireEvent.click(start);
    await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
    const set = calls.filter((c) => c.name === 'setConfigSecret');
    expect(set).toHaveLength(1);
    expect(set[0].args).toEqual(['p1', 'e-dev', 'NPMRC']);
    expect(set[0].body).toEqual({ value: '//registry.example/:_authToken=t0k3n' });
    // The secret is set before the build is asked for.
    expect(calls.findIndex((c) => c.name === 'setConfigSecret')).toBeLessThan(calls.findIndex((c) => c.name === 'startBuild'));
    expect(calls.find((c) => c.name === 'startBuild')?.body).toEqual({ environment_id: 'e-dev', ref: 'feature/form' });
    expect((await el('[data-deploy-notice]')).textContent).toContain('cluster_build_started_ref');
    await waitFor(() => expect(document.querySelector('[data-build-dialog]')).toBeNull());
  });

  it('builds at once when every secret is set', async () => {
    setUp({ plan: { build_secrets: [nuget] } });
    await openDialog();
    expect(document.querySelector('[data-build-dialog-ask]')).toBeNull();
    await startFromDialog();
    await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
    expect(calls.some((c) => c.name === 'setConfigSecret')).toBe(false);
  });

  it('answers a missing input into the build configuration before the build', async () => {
    setUp({ plan: { inputs: [{ part: 'acme/shop:api', key: 'health_path', kind: 'health_path', prompt: 'Where it answers', set: false }] } });
    await openDialog();
    const input = document.querySelector('[data-build-dialog-ask-input="health_path"] input') as HTMLInputElement;
    fireEvent.change(input, { target: { value: '/ready' } });
    await startFromDialog();
    await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
    expect(calls.find((c) => c.name === 'saveBuildConfiguration')?.body).toEqual({ parts: [{ id: 'acme/shop:api', health_path: '/ready' }] });
    expect(calls.findIndex((c) => c.name === 'saveBuildConfiguration')).toBeLessThan(calls.findIndex((c) => c.name === 'startBuild'));
  });

  it('offers no build the dialog cannot clear, saying why', async () => {
    setUp({ plan: { refusal: { code: 'ENVIRONMENT_HAS_NO_BUILDER', message: 'no builder image' } } });
    await openDialog();
    expect((await el('[data-build-dialog] [role="alert"]')).textContent).toContain('ENVIRONMENT_HAS_NO_BUILDER');
    expect(((await el('[data-build-dialog-start]')) as HTMLButtonElement).disabled).toBe(true);
  });

  it('says how long it takes from the builds made there', async () => {
    setUp({
      plan: {},
      extraBuilds: [
        buildNode('n9', { build_id: 'studio-9', where: 'studio', status: 'passed', product: 'shop', started_at: '2026-11-10T09:00:00Z', duration_ms: 600000, environment_id: 'e-dev' }),
      ],
    });
    await openDialog();
    expect((await el('[data-build-dialog-estimate]')).textContent).toContain('build_dialog_minutes_many 10');
  });
});

describe('ReleasesScreen › Environment of a project with its own build', () => {
  const image = { app: 'web', name: 'shop', dockerfile: 'Dockerfile' };
  /** Studio's default chart runs the one image: it needs an address. */
  const defaultChart = { kind: 'own', images: [image], chart: null, web: { port: 8080 } };
  /** The repository's own chart: its settings as key/value rows. */
  const repoChart = { kind: 'own', images: [image], chart: 'deploy/chart' };
  const openEnvironment = async (env: string) => {
    window.history.replaceState(null, '', `/?rel.stage=environment&rel.env=${env}`);
    render(<ReleasesScreen bridge={null} />);
    return el('[data-environment-chosen] [data-own-environment-settings]');
  };
  /** Waits for the settings' Deploy to be enabled. */
  const deployButton = (settings: HTMLElement) =>
    waitFor(() => {
      const b = settings.querySelector('[data-own-deploy-run]') as HTMLButtonElement;
      if (b.disabled) throw new Error('not yet');
      return b;
    });

  beforeEach(() => {
    scope.project = 'p1';
    window.history.replaceState(null, '', '/');
    setUp();
  });
  afterEach(() => {
    vi.clearAllMocks();
    window.history.replaceState(null, '', '/');
  });

  it('shows no profiles at all, and hides the profile check the path asks for', async () => {
    const steps = readyPath().steps;
    setUp({
      path: readyPath({
        steps: [
          ...steps.filter((s) => s.id !== 'environment' && s.id !== 'running'),
          {
            id: 'environment',
            state: 'blocked',
            reason: '1 thing is missing before a deploy to prod.',
            environment_id: 'e-prod',
            checklist: [{ code: 'PROFILE_BOUND', text: 'A profile of the product is bound to prod.', done: false }],
            action: { kind: 'bind_profile', label: 'Bind a profile', environment_id: 'e-prod' },
          },
          steps.find((s) => s.id === 'running')!,
        ],
      }),
    });
    service.projectBuild = read('projectBuild', defaultChart);
    const settings = await openEnvironment('e-prod');
    const stage = document.querySelector('[data-stage-panel="environment"]') as HTMLElement;
    expect(stage.querySelector('[data-project-own-environments]')).toBeNull();
    expect(stage.querySelector('[data-environment-config]')).toBeNull();
    expect(stage.querySelector('[data-ladder-detail]')).toBeNull();
    expect(stage.querySelector('[data-check="PROFILE_BOUND"]')).toBeNull();
    expect(stage.querySelector('[data-path-action="bind_profile"]')).toBeNull();
    expect(stage.textContent).not.toMatch(/profile/i);
    // No previews: prod allows none.
    expect(stage.querySelector('[data-environment-previews]')).toBeNull();
    // The table stays.
    expect(stage.querySelector('[data-environments-grid]')).toBeTruthy();
    expect(settings.querySelector('[data-own-secrets]')?.textContent).toContain('own_secrets');
  });

  it('saves the address into the binding values, binding the environment by itself', async () => {
    service.projectBuild = read('projectBuild', defaultChart);
    const settings = await openEnvironment('e-prod');
    const deploy = settings.querySelector('[data-own-deploy-run]') as HTMLButtonElement;
    // The default chart needs an address before anything is deployed.
    expect(deploy.disabled).toBe(true);
    expect(settings.querySelector('[data-own-deploy-why]')?.textContent).toBe('own_address_first');
    fireEvent.change(settings.querySelector('[data-own-address-input]') as HTMLInputElement, {
      target: { value: 'https://Shop.Example.org/' },
    });
    fireEvent.click(settings.querySelector('[data-own-address-save]') as HTMLElement);
    await waitFor(() => expect(calls.some((c) => c.name === 'saveBindings')).toBe(true));
    expect(calls.find((c) => c.name === 'saveBindings')?.body).toEqual({
      items: [
        { profile: 'prod', environment_id: 'e-dev' },
        { profile: 'prod', environment_id: 'e-prod', values: { host: 'shop.example.org' } },
      ],
    });
  });

  it('a deploy to an environment nothing is bound to binds it first', async () => {
    service.projectBuild = read('projectBuild', repoChart);
    const settings = await openEnvironment('e-prod');
    // A repository chart: its own settings, no address required.
    expect(settings.querySelector('[data-own-values]')).toBeTruthy();
    expect(settings.querySelector('[data-own-address]')).toBeNull();
    fireEvent.click(await deployButton(settings));
    await waitFor(() => expect(calls.some((c) => c.name === 'createDeployment')).toBe(true));
    const order = calls.filter((c) => c.name === 'saveBindings' || c.name === 'createDeployment').map((c) => c.name);
    expect(order).toEqual(['saveBindings', 'createDeployment']);
    expect(calls.find((c) => c.name === 'saveBindings')?.body).toEqual({
      items: [
        { profile: 'prod', environment_id: 'e-dev' },
        { profile: 'prod', environment_id: 'e-prod' },
      ],
    });
    expect(calls.find((c) => c.name === 'createDeployment')?.body).toEqual({ environment_id: 'e-prod', build: 'studio-2' });
  });

  it('deploys to a bound environment without binding again', async () => {
    service.projectBuild = read('projectBuild', repoChart);
    const settings = await openEnvironment('e-dev');
    fireEvent.click(await deployButton(settings));
    await waitFor(() => expect(calls.some((c) => c.name === 'createDeployment')).toBe(true));
    expect(calls.some((c) => c.name === 'saveBindings')).toBe(false);
  });

  it('a project on gears keeps its profiles', async () => {
    window.history.replaceState(null, '', '/?rel.stage=environment&rel.env=e-dev');
    render(<ReleasesScreen bridge={null} />);
    expect(await el('[data-project-own-environments]')).toBeTruthy();
    expect(await el('[data-environment-chosen="dev"] [data-environment-config="dev"]')).toBeTruthy();
    expect(document.querySelector('[data-own-environment-settings]')).toBeNull();
  });
});

describe('ReleasesScreen › a release older than the code', () => {
  const tip = { branch: 'main', commit: 'abc1234def567890', behind: [{ commit: 'c3f4137e162a', commits: 3 }] };
  const stalePath = () =>
    readyPath({
      current: 'build',
      tip,
      steps: readyPath().steps.map((s) =>
        s.id === 'build'
          ? {
              ...s,
              state: 'stale' as const,
              reason: '3 new commits on main since build studio-2 (c3f4137e).',
              action: { kind: 'build', label: 'Build a new release (abc1234)', commit: tip.commit, build_id: 'studio-2' },
            }
          : s.id === 'image'
            ? { ...s, state: 'stale' as const }
            : s
      ),
    });
  beforeEach(() => {
    scope.project = 'p1';
    window.history.replaceState(null, '', '/');
    setUp({ path: stalePath(), builtCommit: 'c3f4137e162a' });
  });
  afterEach(() => {
    vi.clearAllMocks();
    window.history.replaceState(null, '', '/');
  });

  it('offers a new release of the tip by the path, and builds the branch', async () => {
    render(<ReleasesScreen bridge={null} />);
    const offer = await el('[data-new-release]');
    expect(offer.textContent).toContain('new_release_count');
    fireEvent.click(await el('[data-new-release-build]'));
    await startFromDialog();
    await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
    expect(calls.find((c) => c.name === 'startBuild')?.body).toEqual({ environment_id: 'e-dev', ref: 'main' });
    expect((await el('[data-deploy-notice]')).textContent).toContain('new_release_started');
  });

  it('says on the Deploy card that the chosen images are older than the code', async () => {
    render(<ReleasesScreen bridge={null} />);
    await openStage('deploy');
    expect((await el('[data-deploy-moved-on]')).getAttribute('data-deploy-moved-on')).toBe('3');
  });

  it('says nothing of new code when the tip is not known', async () => {
    setUp({ path: readyPath(), builtCommit: 'c3f4137e162a' });
    render(<ReleasesScreen bridge={null} />);
    await openStage('deploy');
    await el('[data-deploy-plan]');
    expect(document.querySelector('[data-new-release]')).toBeNull();
    expect(document.querySelector('[data-deploy-moved-on]')).toBeNull();
  });
});
