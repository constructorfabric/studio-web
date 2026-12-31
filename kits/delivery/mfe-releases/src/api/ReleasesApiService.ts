/**
 * What Project › Releases reads and writes (ported from the prototype's
 * client, ADR-0069 §5): where the project may deploy, its deploys and the
 * decisions on them, previews, a release's chart values and secrets, a
 * Studio build's log (all `studio-environments`, ADR-0043/0045/0048/0055);
 * the builds, CI runs and repositories the artifact sync keeps, and Build in
 * CI (`studio-artifact-ingest`); a deploy's run (`studio-tasks`); the
 * project config's build workflow and the tenants' users, to name people
 * (`account-management`).
 */

import { BaseApiService, RestEndpointProtocol, RestProtocol } from '@gears-frontx/react';
import { fetchProjectArtifacts, type ArtifactKind } from '@constructor-studio/project-git-shared/artifacts/model';
import type {
  ArtifactNodePage,
  BuildConfiguration,
  BuildOutputList,
  EditionGuarantees,
  OutputDownloadRequest,
  OutputDownloadRequestList,
  BuildLog,
  BuildRefs,
  BuildSetupView,
  ConfigSecret,
  Connection,
  Deployment,
  DeploymentList,
  DeploymentRequest,
  DeploymentStatus,
  DetectedBuild,
  EnvironmentBinding,
  EnvironmentList,
  Items,
  ProjectArchiveState,
  ProjectBuild,
  ProjectBuildConfig,
  ProjectImage,
  ProjectTargets,
  TaskRun,
  UserPage,
  DeployEnvironment,
  DeployEnvironmentInput,
  DeploymentLogs,
  EnvironmentBuild,
  MyResearchProjects,
  ProjectPath,
  ResearchBuildImage,
  ResearchHardware,
  StudioBuildRequest,
  StudioBuildStarted,
  BuildPlanView,
} from './types';

const ENV = '/studio-environments/v1';
const enc = encodeURIComponent;
const project = (projectId: string) => `project_id=${enc(projectId)}`;
const org = (organizationId: string) => `organization_id=${enc(organizationId)}`;

/** Project attributes live in this tenant-metadata type (the prototype's PROJECT_CONFIG_TYPE). */
const PROJECT_CONFIG = 'gts.cf.core.am.tenant_metadata.v1~cf.studio.project.config.v1~';

export interface ProjectParams {
  projectId: string;
}

export interface ProjectPathParams extends ProjectParams {
  /** What else the answer should carry: `targets`, `deployments`, comma-separated. */
  include?: string;
}

export interface NodesParams extends ProjectParams {
  type: ArtifactKind;
  limit: number;
  sort?: 'updated';
  /** The organization the query reads in; null reads `/nodes`. */
  orgId: string | null;
}

export class ReleasesApiService extends BaseApiService {
  constructor() {
    const restProtocol = new RestProtocol({ timeout: 30000 });
    const restEndpoints = new RestEndpointProtocol(restProtocol);
    // The gateway prefix: every path below names its gear.
    super({ baseURL: '/cf' }, restProtocol, restEndpoints);
  }

  private get rest() {
    return this.protocol(RestEndpointProtocol);
  }

  /* ── studio-environments ── */

  /** Where the project's product can be deployed: the environments, the bindings, the secret keys. */
  readonly targets = this.protocol(RestEndpointProtocol).queryWith<ProjectTargets, ProjectParams>(
    ({ projectId }) => `${ENV}/targets?${project(projectId)}`
  );

  /**
   * Where the project stands from its product to running, one read (#1050).
   * `include` (`targets`, `deployments`, comma-separated) asks the answer to
   * carry what the server read to make it, so the caller does not read it again.
   */
  readonly projectPath = this.protocol(RestEndpointProtocol).queryWith<ProjectPath, ProjectPathParams>(
    ({ projectId, include }) =>
      `${ENV}/project-path?${project(projectId)}${include ? `&include=${enc(include)}` : ''}`
  );

  /** One deploy, with its cause when it failed. */
  readonly deployment = this.protocol(RestEndpointProtocol).queryWith<Deployment, ProjectParams & { id: string }>(
    ({ projectId, id }) => `${ENV}/deployments/${enc(id)}?${project(projectId)}`
  );

  /** The end of a deploy's logs: its containers', or its Research services'. Named by
   *  the project, so the server reads its organization whoever the caller's home is. */
  readonly deploymentLogs = this.protocol(RestEndpointProtocol).queryWith<DeploymentLogs, ProjectParams & { id: string }>(
    ({ projectId, id }) => `${ENV}/deployments/${enc(id)}/logs?${project(projectId)}`
  );

  /** What Research says now of each image of a Research build (kept 30 s by the server). */
  readonly researchBuildImages = this.protocol(RestEndpointProtocol).queryWith<
    { items: ResearchBuildImage[]; total: number },
    ProjectParams & { buildId: string }
  >(({ projectId, buildId }) => `${ENV}/builds/${enc(buildId)}/images?${project(projectId)}`);

  /** One build as Studio keeps it, with its cause when it failed. */
  readonly build = this.protocol(RestEndpointProtocol).queryWith<EnvironmentBuild, ProjectParams & { buildId: string }>(
    ({ projectId, buildId }) => `${ENV}/builds/${enc(buildId)}?${project(projectId)}`
  );

  /** The refs a build of the project can take: its branches from the server's checkout, and the one proposed.
   *  `fetch` brings the checkout's branches up to the provider first (a branch pushed a moment ago). */
  readonly buildRefs = this.protocol(RestEndpointProtocol).queryWith<BuildRefs, ProjectParams & { fetch?: boolean }>(
    ({ projectId, fetch }) => `${ENV}/project-build/refs?${project(projectId)}${fetch ? '&fetch=true' : ''}`
  );

  /** Build the product in an environment: its cluster, or Constructor Research; `ref` a branch, tag or commit. */
  startBuild(projectId: string) {
    return this.rest.mutation<StudioBuildStarted, StudioBuildRequest>('POST', `${ENV}/builds?${project(projectId)}`);
  }

  /** What the same build would do, without starting it: images, build secrets set or not (never their values), inputs, refusal. */
  buildPlan(projectId: string) {
    return this.rest.mutation<BuildPlanView, StudioBuildRequest>('POST', `${ENV}/builds/plan?${project(projectId)}`);
  }

  /** The caller's own Research projects (#1053); refused without the kit or a sign-in. */
  readonly myResearchProjects = this.protocol(RestEndpointProtocol).queryWith<MyResearchProjects, ProjectParams>(
    ({ projectId }) => `${ENV}/research/my-projects?${project(projectId)}`
  );

  readonly myResearchHardware = this.protocol(RestEndpointProtocol).queryWith<
    { items: ResearchHardware[]; total: number },
    ProjectParams & { researchProject: string }
  >(({ projectId, researchProject }) => `${ENV}/research/my-projects/${enc(researchProject)}/hardware?${project(projectId)}`);

  /** Add one of the project's own environments: a Research one runs on the caller's sign-in. */
  createProjectEnvironment(projectId: string) {
    return this.rest.mutation<DeployEnvironment, DeployEnvironmentInput>(
      'POST',
      `${ENV}/project-environments?${project(projectId)}`
    );
  }

  /** The project's deploys, newest first. */
  readonly deployments = this.protocol(RestEndpointProtocol).queryWith<DeploymentList, ProjectParams>(
    ({ projectId }) => `${ENV}/deployments?${project(projectId)}`
  );

  /** Ask for a deploy: queued, or waiting for an administrator in a protected environment. */
  createDeployment(projectId: string) {
    return this.rest.mutation<Deployment, DeploymentRequest>('POST', `${ENV}/deployments?${project(projectId)}`);
  }

  /** Deploy the images a Research build made, building nothing: continues a build that
   *  failed after its images were asked for, or redeploys an earlier one. */
  deployBuiltImages(projectId: string, buildId: string) {
    return this.rest.mutation<Deployment, { environment_id: string }>(
      'POST',
      `${ENV}/builds/${enc(buildId)}/deploy?${project(projectId)}`
    );
  }

  /** How the project builds (ADR-0054 §7): on gears, or from its repository's own Dockerfiles and chart. */
  readonly projectBuild = this.protocol(RestEndpointProtocol).queryWith<ProjectBuild, ProjectParams>(
    ({ projectId }) => `${ENV}/project-build?${project(projectId)}`
  );

  /** Set how the project builds; `{ kind: 'gears' }` goes back to the product description. */
  saveProjectBuild(projectId: string) {
    return this.rest.mutation<ProjectBuild, ProjectBuild>('PUT', `${ENV}/project-build?${project(projectId)}`);
  }

  /** A build as a `.json` file in the project's repository writes it, read from the
   *  server's checkout to fill the form; nothing is saved. 404 when there is none. */
  readonly projectBuildFile = this.protocol(RestEndpointProtocol).queryWith<ProjectBuild, ProjectParams & { path: string }>(
    ({ projectId, path }) => `${ENV}/project-build/file?${project(projectId)}&path=${enc(path)}`
  );

  /** An own build proposed from the repository's Dockerfile and chart, read from the
   *  server's checkout; nothing is saved. */
  readonly projectBuildDetected = this.protocol(RestEndpointProtocol).queryWith<DetectedBuild, ProjectParams>(
    ({ projectId }) => `${ENV}/project-build/detected?${project(projectId)}`
  );

  /** The Build tab (ADR-0089): every deployable part read from the project's repositories,
   *  with the build configuration its members chose; needs no environment. */
  readonly buildSetup = this.protocol(RestEndpointProtocol).queryWith<BuildSetupView, ProjectParams>(
    ({ projectId }) => `${ENV}/build-setup?${project(projectId)}`
  );

  /** Replace the build configuration (where builds run and publish, per-part changes); answers the Build tab again. */
  saveBuildConfiguration(projectId: string) {
    return this.rest.mutation<BuildSetupView, BuildConfiguration>('PUT', `${ENV}/build-setup/configuration?${project(projectId)}`);
  }

  /** The project's own settings (`project_settings`), read by Settings' build section only for
   *  whether the project is archived, when it offers no change. */
  readonly projectArchiveState = this.protocol(RestEndpointProtocol).queryWith<ProjectArchiveState, ProjectParams>(
    ({ projectId }) => `/studio-organizations/v1/project-settings?${project(projectId)}`
  );

  /** The organization's environments: read here only for `may_manage`, whether the caller decides deploys. */
  readonly environments = this.protocol(RestEndpointProtocol).queryWith<EnvironmentList, { organizationId: string }>(
    ({ organizationId }) => `${ENV}/environments?${org(organizationId)}`
  );

  /** Approve or decline a deploy to a protected environment. */
  decideDeployment(organizationId: string, id: string) {
    return this.rest.mutation<Deployment, { action: 'approve' | 'decline'; reason?: string }>(
      'POST',
      `${ENV}/deployments/${enc(id)}/decisions?${org(organizationId)}`
    );
  }

  /** The release's workloads and hosts, read from its cluster now; named by the project. */
  readonly deploymentStatus = this.protocol(RestEndpointProtocol).queryWith<
    DeploymentStatus,
    ProjectParams & { id: string }
  >(({ projectId, id }) => `${ENV}/deployments/${enc(id)}/status?${project(projectId)}`);

  /** Take a preview out (ADR-0055): its namespace goes, with everything in it. */
  removePreview(projectId: string, deploymentId: string) {
    return this.rest.mutation<{ run_id: string }, void>('DELETE', `${ENV}/previews/${enc(deploymentId)}?${project(projectId)}`);
  }

  /** Save the project's bindings: which profile each environment runs, with its chart values. */
  saveBindings(projectId: string) {
    return this.rest.mutation<{ items: EnvironmentBinding[]; total: number }, { items: EnvironmentBinding[] }>(
      'PUT',
      `${ENV}/bindings?${project(projectId)}`
    );
  }

  /** Set a secret of the project's configuration in an environment; the value never comes back. */
  setConfigSecret(projectId: string, environmentId: string, key: string) {
    return this.rest.mutation<ConfigSecret, { value: string }>(
      'PUT',
      `${ENV}/config-secrets/${enc(key)}?${project(projectId)}&environment_id=${enc(environmentId)}`
    );
  }

  deleteConfigSecret(projectId: string, environmentId: string, key: string) {
    return this.rest.mutation<void, void>(
      'DELETE',
      `${ENV}/config-secrets/${enc(key)}?${project(projectId)}&environment_id=${enc(environmentId)}`
    );
  }

  /** A build Studio runs, step by step, read from its pod now; 404 once the pod is gone. */
  readonly buildLog = this.protocol(RestEndpointProtocol).queryWith<BuildLog, ProjectParams & { buildId: string }>(
    ({ projectId, buildId }) => `${ENV}/builds/${enc(buildId)}/log?${project(projectId)}`
  );

  /** The images a build put in registries, as Studio recorded them. */
  readonly buildImages = this.protocol(RestEndpointProtocol).queryWith<
    { items: ProjectImage[]; total: number },
    ProjectParams & { buildId: string }
  >(({ projectId, buildId }) => `${ENV}/images?${new URLSearchParams({ project_id: projectId, build_id: buildId })}`);

  /* ── studio-product ── */

  /** The product's description Studio keeps: its latest revision's text names the profiles. */
  readonly productDescription = this.protocol(RestEndpointProtocol).queryWith<
    { latest?: { text?: string | null } | null },
    ProjectParams
  >(({ projectId }) => `/studio-product/v1/product-description?${project(projectId)}`);

  /* ── studio-artifact-ingest ── */

  /**
   * The artifact sync's nodes of one kind in the project: builds, CI runs,
   * repositories. Through `POST /studio-domain-model/v1/query` where the
   * organization's artifacts are answered from the model, else
   * `GET /studio-artifact-ingest/v1/nodes` (`fetchProjectArtifacts`).
   */
  readonly nodes = ({ projectId, type, limit, sort, orgId }: NodesParams) => ({
    fetch: (_options?: { staleTime?: number }): Promise<ArtifactNodePage> =>
      fetchProjectArtifacts(orgId, projectId, type, { limit, sort }) as Promise<ArtifactNodePage>,
  });

  /** Build in CI (ADR-0045 phase 3): start the workflow named, on a ref or the repository's branch. */
  dispatchBuild(projectId: string) {
    return this.rest.mutation<
      { repo: string; workflow: string; ref: string },
      { repo?: string; workflow?: string; ref?: string }
    >('POST', `/studio-artifact-ingest/v1/builds/dispatch?${project(projectId)}`);
  }

  /** What the project's builds made: CI artifacts and releases with their files. */
  readonly outputs = this.protocol(RestEndpointProtocol).queryWith<BuildOutputList, ProjectParams>(
    ({ projectId }) => `/studio-artifact-ingest/v1/outputs?${project(projectId)}`
  );

  /** A short-lived link to one output, once a reviewer approved it where build protection holds it. */
  readonly outputDownload = this.protocol(RestEndpointProtocol).queryWith<
    { url: string },
    { projectId: string; outputId: string; asset: string | null }
  >(({ projectId, outputId, asset }) => {
    const query = asset ? `${project(projectId)}&asset_id=${enc(asset)}` : project(projectId);
    return `/studio-artifact-ingest/v1/outputs/${enc(outputId)}/download?${query}`;
  });

  /* ── studio-kits: what the edition guarantees ── */

  readonly edition = this.protocol(RestEndpointProtocol).query<EditionGuarantees>('/studio-kits/v1/edition');

  /* ── studio-theia: reviewed downloads of build outputs (#1306) ── */

  /** The caller's own download requests in the organization, newest first. Read with `staleTime: 0`. */
  readonly myDownloads = this.protocol(RestEndpointProtocol).queryWith<
    OutputDownloadRequestList,
    { organizationId: string }
  >(({ organizationId }) => `/studio-theia/v1/transfers/downloads?${org(organizationId)}&mine=true`);

  /** Ask for a build output: a reviewer of the organization approves or declines it. */
  requestOutputDownload() {
    return this.rest.mutation<
      OutputDownloadRequest,
      { project_id: string; output_id: string; asset?: string; reason?: string }
    >('POST', '/studio-theia/v1/transfers/downloads');
  }

  /* ── studio-tasks: a deploy's run ── */

  readonly taskRun = this.protocol(RestEndpointProtocol).queryWith<TaskRun, { runId: string; tenantId: string }>(
    ({ runId, tenantId }) => `/studio-tasks/v1/runs/${enc(runId)}?tenant=${enc(tenantId)}`
  );

  /* ── studio-connector: the places a rung stands on ── */

  /** Connections visible from the project: its own, or inherited. */
  readonly connections = this.protocol(RestEndpointProtocol).queryWith<Items<Connection>, { tenantId: string }>(
    ({ tenantId }) => `/studio-connector/v1/connections?tenant=${enc(tenantId)}`
  );

  /* ── account-management ── */

  /** The project's config (tenant metadata); 404 when nobody wrote it. */
  readonly projectConfig = this.protocol(RestEndpointProtocol).queryWith<{ value: ProjectBuildConfig }, ProjectParams>(
    ({ projectId }) => `/account-management/v1/tenants/${enc(projectId)}/metadata/${PROJECT_CONFIG}`
  );

  /** Write the whole config back: the caller merges, the metadata is one object. */
  putProjectConfig(projectId: string) {
    return this.rest.mutation<unknown, ProjectBuildConfig>(
      'PUT',
      `/account-management/v1/tenants/${enc(projectId)}/metadata/${PROJECT_CONFIG}`
    );
  }

  readonly tenantUsers = this.protocol(RestEndpointProtocol).queryWith<UserPage, { tenantId: string; cursor?: string }>(
    ({ tenantId, cursor }) => {
      const qs = new URLSearchParams({ limit: '200' });
      if (cursor) qs.set('cursor', cursor);
      return `/account-management/v1/tenants/${enc(tenantId)}/users?${qs}`;
    }
  );
}
