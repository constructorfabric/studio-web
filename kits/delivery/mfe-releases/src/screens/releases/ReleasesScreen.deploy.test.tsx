// Deploy: the Deploy stage, Deploy to… and the Environment of a project with its own build.
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { stubResizeObserver } from '@constructor-studio/shell-sdk/testing';
import type { ProjectTargets } from '../../api/types';
import {
  service,
  calls,
  scope,
  read,
  env,
  deployment,
  buildNode,
  readyPath,
  setUp,
  el,
  openStage,
} from './__test-utils__/releasesScreen';

// The lists are the kit's DataGrid, which measures its header.
stubResizeObserver();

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
vi.mock('@gears-frontx/react', async (importOriginal) => {
  const fixture = await import('./__test-utils__/releasesScreen');
  return {
    ...(await importOriginal<typeof import('@gears-frontx/react')>()),
    apiRegistry: { getService: () => fixture.service },
    useSharedProperty: () => fixture.scope.project,
    useMfeBridge: () => null,
    // The shared path strip's own dictionary: its words as `path.<key>`.
    useScreenTranslations: () => ({ isLoaded: true }),
    useTranslation: () => ({ language: 'en', t: (key: string) => `path.${key.split(':').pop()}` }),
  };
});

import { ReleasesScreen } from './ReleasesScreen';

/** How long DeployDialog waits between reads of a build it follows. */
const FOLLOW_MS = 4000;

describe('ReleasesScreen', () => {
  beforeEach(() => {
    scope.project = 'p1';
    window.history.replaceState(null, '', '/');
    setUp();
  });
  afterEach(() => {
    vi.useRealTimers();
    vi.clearAllMocks();
    window.history.replaceState(null, '', '/');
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
      // The dialog reads the build again every FOLLOW_MS (DeployDialog.tsx); the
      // fake clock jumps that wait instead of the runner sitting through it.
      vi.useFakeTimers({ shouldAdvanceTime: true });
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
      await waitFor(() => expect(calls.some((c) => c.name === 'startBuild')).toBe(true));
      const followed = () => calls.some((c) => c.name === 'deployment' && (c.args[0] as { id?: string } | undefined)?.id === 'd-run');
      expect(followed()).toBe(false);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(FOLLOW_MS + 1_000);
      });
      await waitFor(() => expect(followed()).toBe(true));
      expect(calls.some((c) => c.name === 'createDeployment')).toBe(false);
    });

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
