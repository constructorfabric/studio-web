/**
 * The wire shapes Project › Releases reads, copied from the prototype's
 * client (src/api.ts at 00828880) so the models ported with them keep their
 * types. The first part is infrastructure-mfe's copy, unchanged (packages do
 * not share src): studio-environments (ADR-0043, ADR-0048, ADR-0054–0064),
 * the studio-connector connections, account-management's users. What only a
 * project's Releases reads -- its targets, bindings and secrets, a Studio
 * build's log, a task run, the project config's build workflow -- is at the end.
 */

export interface User {
  id: string;
  username: string;
  email?: string;
  display_name?: string;
}

export interface Connection {
  id: string;
  /** Tenant holding this connection: the viewed one, or an ancestor when inherited. */
  owner_tenant_id: string;
  provider: string;
  label: string;
  /** Account the credential belongs to, captured when it was verified. */
  account: string;
  base_url: string;
  /** personal | workspace | organization */
  scope: string;
  /** credstore reference of the token — pass as token_ref when launching a session.
   *  Empty for a connection stored without one (a public gear repository). */
  secret_ref: string;
  created_at_epoch_secs: number;
  /** The provider's options: a gear repository's `ref` and `source_id`. */
  options?: Record<string, string>;
  /** Whether the caller created it: a person's own connections are listed on
   *  their profile, a tenant's shared ones on the tenant. */
  mine?: boolean;
}

export interface ConnectorIdentity {
  account: string;
  display_name?: string;
  /** What else the test looked at: for a cluster, each right the bootstrap
   *  manifest gives (ADR-0043). Reported only; the test passed regardless. */
  checks?: { name: string; ok: boolean; detail: string }[];
}

export interface ConnectionTest extends ConnectorIdentity {
  connection: Connection;
}

/** What runs an environment's products: a cluster, or Constructor Research (ADR-0049). */
export type EnvironmentKind = "kubernetes" | "research";

export interface DeployEnvironment {
  id: string;
  name: string;
  description: string;
  /** Absent on environments written before kinds: a cluster. */
  kind?: EnvironmentKind;
  /** The organization's `kubernetes` connection, or its `research` one. */
  connection_id: string;
  /** For `research`: the Research project products run in, and the hardware. */
  research_project?: string | null;
  research_hardware?: string | null;
  /** Image registry prefix (`ghcr.io/acme`); empty: images as generated. */
  registry: string;
  /** The organization's `registry` connection: the cluster pulls with it and
   *  a published chart is fetched with it (ADR-0048). */
  registry_connection_id?: string | null;
  /** `{project}-{environment}` by default. */
  namespace_pattern: string;
  /** `namespace`: a Postgres of the product's own in its namespace (ADR-0048). */
  database: "none" | "shared" | "namespace";
  /** The image of a `namespace` database; absent: pgvector/pgvector:pg18. */
  database_image?: string | null;
  /** A deploy waits for an organization administrator's approval. */
  protected: boolean;
  /** How strictly a product is checked for it (ADR-0060): `dev` checks the
   *  profile as a development one; absent from an older backend. */
  strictness?: "dev" | "prod";
  /** The environment a release must have succeeded in first. */
  promote_from?: string | null;
  /** The projects that may deploy here; absent: all of them. */
  projects?: string[] | null;
  /** The project that keeps it (ADR-0054); absent: the organization's. */
  project_id?: string | null;
  /** Whether projects may preview a build here (ADR-0055); absent: no. */
  previews?: PreviewSettings | null;
  /** The build Job's image, from the organization's own mirror and pinned by
   *  digest (`image@sha256:…`); absent: the one Studio ships with. */
  builder_image?: string | null;
  /** The registry connection the cluster pulls the builder image with. */
  builder_registry_connection_id?: string | null;
  /** A read-only registry identity the cluster pulls the product with; absent:
   *  it gets the push connection's credential, which can write. */
  registry_pull_connection_id?: string | null;
  /** Where a build runs: a pattern, `{project}-build` by default. */
  build_namespace?: string | null;
  /** The namespaces the cluster gives, when Studio may not create its own. */
  namespaces?: string[] | null;
  /** The registry token a build gets may reach past the project's own path. */
  allow_broad_registry_token?: boolean | null;
  /** Where a product's infra services run here (ADR-0064); absent: with the product. */
  infra?: InfraPlacement | null;
  /** What the server thinks is risky about how it is set up, one sentence each. */
  warnings?: string[];
  /** The code of each of `warnings`, in order: `PULL_USES_PUSH_LOGIN` while
   *  the cluster pulls with the push login. Absent from an older backend. */
  warning_codes?: string[];
  updated_by: string;
  updated_at: string;
}

/** Whether an environment's cluster is ready for Studio (`GET …/readiness`). */
export type ReadinessLevel = "bootstrapped" | "namespace_limited" | "partial" | "unreachable";

export interface EnvironmentReadiness {
  level: ReadinessLevel;
  /** What the bootstrap would have given and the cluster does not. */
  missing: string[];
  /** The namespaces Studio may use there. */
  namespaces: string[];
  bootstrap_version?: string | null;
  /** The cluster enforces Studio's policy on what runs in its namespaces. */
  policy_enforced: boolean;
  detail?: string | null;
  /** What the environment's own setup should fix, though the cluster is ready. */
  warnings?: string[];
  /** The code of each of `warnings` (`PULL_USES_PUSH_LOGIN`). */
  warning_codes?: string[];
}

/** What an environment says of previews (ADR-0055). */
export interface PreviewSettings {
  /** Wildcard DNS to the cluster's ingress: a preview answers at
   *  `<namespace>.<domain>`. Empty: no address. */
  domain: string;
  /** Absent: the cluster's default Ingress class. */
  ingress_class?: string | null;
  /** How long a preview lives, and the most anybody may ask for. */
  ttl_hours?: number | null;
  /** How many previews one project keeps there at once. */
  max_live?: number | null;
}

/** A deployment that is a preview (ADR-0055). */
export interface DeploymentPreview {
  name: string;
  expires_at: string;
  host?: string | null;
  removed_at?: string | null;
  removal_error?: string | null;
}

/** What an administrator sends for an environment. */
export interface DeployEnvironmentInput {
  name: string;
  description: string;
  kind?: EnvironmentKind;
  connection_id: string;
  research_project?: string | null;
  research_hardware?: string | null;
  registry: string;
  registry_connection_id?: string | null;
  namespace_pattern?: string;
  database: "none" | "shared" | "namespace";
  database_image?: string | null;
  protected: boolean;
  promote_from?: string | null;
  projects?: string[] | null;
  previews?: PreviewSettings | null;
  builder_image?: string | null;
  builder_registry_connection_id?: string | null;
  registry_pull_connection_id?: string | null;
  build_namespace?: string | null;
  namespaces?: string[] | null;
  allow_broad_registry_token?: boolean | null;
  /** Where a product's infra services run (ADR-0064); absent: with the product. */
  infra?: InfraPlacement | null;
  /** How strictly a product is checked for it (ADR-0060 §5); absent: `prod`
   *  when protected, else `dev`. */
  strictness?: "dev" | "prod" | null;
}

/** Where an environment runs a product's infra services (ADR-0064 §3). */
export interface InfraPlacement {
  /** `with_product`: in the product's namespace, one of each per environment
   *  (always so in a dev environment). `shared`: the organization's place. */
  placement: "with_product" | "shared";
  shared: InfraSharedService[];
  /** The Ingress a generated chart routes a service's `public_url` with. */
  ingress?: InfraIngress | null;
}

/** How a service placed with the product is reached at its `public_url`. */
export interface InfraIngress {
  /** `ingressClassName`; absent: the environment's preview class. */
  class?: string | null;
  /** The TLS secret of an `https://` address. */
  tls_secret?: string | null;
  annotations?: Record<string, string>;
}

/** One service the organization runs for every product of an environment. */
export interface InfraSharedService {
  service: string;
  namespace?: string | null;
  /** Capability -> its value (`oidc.issuer` -> the issuer). Not secret. */
  provides: Record<string, string>;
}

/** An infra service's passport, from its `service.gdl` (`kind = "infra"`). */
export interface InfraPassport {
  name: string;
  version?: string | null;
  description?: string | null;
  /** The image as its publisher names it. */
  image?: string | null;
  ports: Record<string, number>;
  health?: string | null;
  args: string[];
  config: Record<string, string>;
  secrets: string[];
  /** Capability -> template of its value. */
  provides: Record<string, string>;
  stateful: boolean;
  storage?: string | null;
  data_path?: string | null;
  chart?: string | null;
  chart_version?: string | null;
}

/** One infra service of a project's product (ADR-0064). */
export interface InfraService {
  passport: InfraPassport;
  /** Imported into the project's path, by digest. */
  image?: string | null;
  /** A ready chart under the project's path; absent: generated from the passport. */
  chart_ref?: string | null;
  chart_version?: string | null;
  chart_values?: Record<string, unknown> | null;
  /** Where people reach it: `{public_url}`. Placed with the product, its
   *  generated chart routes it with an Ingress. */
  public_url?: string | null;
  /** Files its container reads, by absolute path; text with the same
   *  template names as `provides` (`{secret.KEY}`, `{public_url}`). Mounted
   *  read-only by a generated chart. */
  files?: Record<string, string>;
  /** Arguments after the passport's (`--import-realm`). */
  args?: string[];
}

/** What a deploy does with one infra service. */
export interface InfraPlanItem {
  service: string;
  placement: "with_product" | "shared";
  install: "database" | "chart" | "generated" | "shared";
  image?: string | null;
  chart?: string | null;
  provides: { capability: string; variable: string }[];
  refusal_code?: string | null;
  refusal?: string | null;
  /** The address its generated chart routes to it with an Ingress. */
  route?: string | null;
  /** What the deploy does not apply of what the project says of it. */
  notes?: string[];
}

/** What a deploy of the project to one environment does with its infra services. */
export interface InfraPlan {
  environment_id: string;
  environment_name: string;
  placement: "with_product" | "shared";
  namespace: string;
  items: InfraPlanItem[];
}

/** Where a recorded image runs now. */
export interface ImageRunning {
  environment_id: string;
  environment_name: string;
  deployment_id: string;
  namespace: string;
  deployed_at: string;
}

export type ImageKind = "image" | "chart";

export type ImageState = "present" | "missing" | "deleted" | "retained";

/** An image or chart the project put in a registry, as Studio recorded it. */
export interface ProjectImage {
  id: string;
  project_id: string;
  registry_connection_id?: string | null;
  registry_host: string;
  repository: string;
  /** What a deploy names it by: `host/repository@digest` or `:tag`. */
  reference: string;
  tags: string[];
  digest: string;
  media_type?: string | null;
  size_bytes?: number | null;
  platforms: string[];
  build_id?: string | null;
  app?: string | null;
  commit?: string | null;
  description_revision?: number | null;
  lock_hash?: string | null;
  pushed_by?: string | null;
  pushed_at: string;
  kind: ImageKind;
  state: ImageState;
  /** Kept whatever the retention says. */
  pinned: boolean;
  /** The image it was copied from, when it was promoted. */
  promoted_from?: string | null;
  /** The external reference it was imported from. */
  source_ref?: string | null;
  running_in: ImageRunning[];
}

/** How long a project's (or every project's) images are kept. */
export interface ImageRetention {
  scope: "project" | "organization";
  keep_last?: number | null;
  keep_days?: number | null;
  /** The project has none of its own: the organization's applies. */
  inherited: boolean;
}

/** The namespace a project was given in an environment (ADR-0062), and where
 *  its builds run there. */
export interface NamespaceAssignment {
  project_id: string;
  environment_id: string;
  namespace: string;
  /** Where its build Job runs; the answer says the namespace itself when the
   *  assignment named none. */
  build_namespace?: string | null;
  /** Who assigned it: a member, or `studio` for a namespace a run made. */
  assigned_by?: string | null;
  assigned_at?: string | null;
}

/** One registry the organization's environments push to or pull from. */
export interface OrgRegistry {
  connection_id: string;
  label: string;
  host: string;
  kind: "ghcr" | "harbor" | "oci";
  prefixes: string[];
  environments: { id: string; name: string }[];
  role: "push" | "pull" | "push_pull";
}

export interface RegistryRepository {
  name: string;
  project_id?: string | null;
  project_name?: string | null;
  /** How many of its versions Studio recorded. */
  recorded: number;
}

export interface RegistryTag {
  /** Absent where the registry's listing does not say it (`VersionDto`). */
  digest?: string | null;
  tags: string[];
  size_bytes?: number | null;
  pushed_at?: string | null;
  image_id?: string | null;
  project_id?: string | null;
  running_in: ImageRunning[];
}

/** Something in a registry that nothing in Studio accounts for. */
export interface RegistryOrphan {
  repository: string;
  digest?: string | null;
  tags: string[];
  reason: "unowned" | "unrecorded" | "undeployed" | "missing";
  image_id?: string | null;
  project_id?: string | null;
}

/** A Constructor Research project, as its integration service names it. */
export interface ResearchProject {
  id: string;
  name: string;
  /** The project's "Deployment" setting: off, Research refuses to build
   *  images there. Absent where Research did not say, or an older backend. */
  deployment_enabled?: boolean | null;
}

/** A hardware configuration of a Research project; a trial one Research ends by its rules. */
export interface ResearchHardware {
  id: string;
  name: string;
  trial: boolean;
}

export type DeploymentState =
  | "awaiting_approval"
  | "declined"
  | "queued"
  | "running"
  | "succeeded"
  | "failed"
  | "cancelled";

/** One deploy: asked for, decided, run -- the record of what runs where. */
export interface Deployment {
  /** A deploy of a build of several components: each further release. */
  components?: { release: string; chart_ref?: string | null; chart_version?: string | null; images: { app: string; image: string }[]; source?: string | null }[];
  id: string;
  project_id: string;
  project_name: string;
  environment_id: string;
  environment_name: string;
  profile: string;
  product: string;
  /** `install` | `uninstall`; absent on records from before uninstall. */
  action?: "install" | "uninstall";
  /** The earlier deployment this one installs again. */
  redeploy_of?: string | null;
  commit?: string | null;
  lock_hash?: string | null;
  /** The build it came from. */
  build?: string | null;
  images: { app: string; image: string }[];
  namespace: string;
  chart_sha256: string;
  /** The published chart it installs (ADR-0048). */
  chart_ref?: string | null;
  chart_version?: string | null;
  state: DeploymentState;
  run_id?: string | null;
  requested_by: string;
  requested_by_name: string;
  requested_at: string;
  decided_by?: string | null;
  decided_by_name?: string | null;
  decided_at?: string | null;
  reason?: string | null;
  outcome?: string | null;
  /** A preview (ADR-0055); absent for a deploy of what runs there. */
  preview?: DeploymentPreview | null;
  /** It runs in Constructor Research (ADR-0049); absent from an older server. */
  research?: boolean;
  /** Where the application answers: a Research application's public address, a preview's host. */
  public_url?: string | null;
  /** Why it failed and what fixes it (#1054); only for a failed deploy. */
  cause?: FailureCause | null;
}

/** One thing to do about a failure (#1054). */
export interface FailureAction {
  /** `open_gear` | `retry` | `provide_secret` | `choose_hardware` |
   *  `ask_organization` | `sign_in` | `check_environment` | `open_log`. */
  kind: string;
  label: string;
  gear?: string | null;
  key?: string | null;
}

/** Why a build or a deploy failed, in words a person acts on (#1054). */
export interface FailureCause {
  /** `GEAR_BUILD_FAILED`, `SECRET_MISSING`, `QUOTA_OR_HARDWARE_LIMIT`,
   *  `RESEARCH_SIGN_IN_EXPIRED`, `IMAGE_PULL_FAILED`, `CLUSTER_UNREACHABLE`,
   *  `CONNECTION_UNREADABLE`, `APP_CRASHED`, `UNKNOWN`. */
  code: string;
  summary: string;
  gear?: string | null;
  key?: string | null;
  lines: string[];
  actions: FailureAction[];
}

/** What a path step's button does, and on what (#1050). */
export interface PathAction {
  kind: string;
  label: string;
  build_id?: string | null;
  environment_id?: string | null;
  deployment_id?: string | null;
  key?: string | null;
  gear?: string | null;
  url?: string | null;
  /** The commit a `build` takes: the tip of the project's branch, when it starts a new release. */
  commit?: string | null;
}

export interface PathCheck {
  /** `ENVIRONMENT` | `PROFILE_BOUND` | `SECRET` | `RESEARCH_SIGN_IN`. */
  code: string;
  text: string;
  done: boolean;
  action?: PathAction | null;
}

export type PathStepId = "product" | "build" | "image" | "environment" | "running";
/** `stale`: was done, but holds code older than the tip of the project's branch. */
export type PathStepState = "done" | "active" | "failed" | "blocked" | "next" | "later" | "stale";

export interface PathStep {
  id: PathStepId;
  state: PathStepState;
  reason: string;
  checklist: PathCheck[];
  action?: PathAction | null;
  cause?: FailureCause | null;
  build_id?: string | null;
  environment_id?: string | null;
  deployment_id?: string | null;
  url?: string | null;
}

/** The caller's own Constructor Research sign-in. */
export interface ResearchSignIn {
  state: "signed_in" | "runs_out" | "expired" | "none";
  days_left?: number | null;
  connection_id?: string | null;
}

/** `GET /studio-environments/v1/project-path` (#1050). */
export interface ProjectPath {
  organization_id: string;
  steps: PathStep[];
  current: PathStepId;
  environment_id?: string | null;
  running_in: { environment_id: string; environment_name: string; url?: string | null }[];
  /** Whether the Constructor Research kit applies: without it no Research target is offered. */
  research_kit: boolean;
  research?: ResearchSignIn | null;
  /**
   * With `include=targets`: the body of `GET /targets` for the project, which
   * the server reads to answer anyway. Absent when not asked for, and from a
   * backend before `include`.
   */
  targets?: ProjectTargets | null;
  /** With `include=deployments`: the body of `GET /deployments` for the project; absent likewise. */
  deployments?: DeploymentList | null;
  /**
   * The project's path from its product to running as every tab draws it
   * (`PathStage` in mfe-shared/path, stages 5-9); absent from a server before it.
   */
  stages?: unknown;
  /** The tip of the project's branch the path was compared with; absent before a sync and from an older server. */
  tip?: CodeTip | null;
}

/** The tip of the project's branch, as the server's checkout last fetched it. */
export interface CodeTip {
  branch: string;
  /** The full SHA of the tip. */
  commit: string;
  /** The builds' and the deploys' commits, each with how many commits it is behind; `commits` absent when not counted. */
  behind: { commit: string; commits?: number | null }[];
}

/** The caller's own Research projects, and the connection they were read with (#1053). */
export interface MyResearchProjects {
  connection_id: string;
  items: ResearchProject[];
  total: number;
}

/** `POST /studio-environments/v1/builds`: a build Studio started. */
/** One branch of the project's repository, as the server's checkout last fetched it. */
export interface BuildRefBranch {
  name: string;
  /** The full SHA of its tip. */
  commit: string;
  /** RFC 3339. */
  committed_at?: string | null;
  subject?: string | null;
}

/** `GET /studio-environments/v1/project-build/refs`: what a build of the project can take. */
export interface BuildRefs {
  /** `owner/name`. */
  repository: string;
  /** What a build takes when no ref is named. */
  base_branch: string;
  /** The ref proposed: the branch last pushed (or the IDE's), else the base. */
  suggested: string;
  /** The server's checkout was synced; without it, no branches. */
  synced: boolean;
  /** Newest tip first. */
  items: BuildRefBranch[];
  total: number;
  /** Asked with `fetch=true` and the branches could not be fetched from the
   *  provider: why. `items` is then the list as the server last had it. */
  fetch_warning?: string | null;
  /** The project's other repositories, each with its own refs: what a build
   *  of several repositories takes from each (`refs` of a build request). */
  sources?: { items: Omit<BuildRefs, 'sources'>[]; total: number };
}

/** One image an own build produces, as its plan says it (#1052). */
export interface BuildPlanImage {
  app: string;
  name: string;
  /** The repository it is built from; absent: the project's own. */
  repository?: string | null;
  dockerfile: string;
  context: string;
  /** The stage of a multi-stage Dockerfile; absent: the last. */
  target?: string | null;
  /** The recipe Studio generated its Dockerfile by; absent: the repository's own. */
  generated?: string | null;
}

/** A configuration secret the Dockerfiles read while they build: its key and whether the environment sets it, never its value. */
export interface BuildPlanSecret {
  key: string;
  used_by: string[];
  set: boolean;
}

/** A build setup question a part needs answered, and whether it is. */
export interface BuildPlanInput {
  part: string;
  key: string;
  kind: 'build_arg' | 'health_path' | string;
  prompt: string;
  set: boolean;
}

/** `POST /studio-environments/v1/builds/plan`: what a build would do, said before it starts (ADR-0062 §8, #1052). */
export interface BuildPlanView {
  environment_id: string;
  environment: string;
  profile: string;
  namespace: string;
  build_namespace: string;
  registry_prefix: string;
  image_repositories: string[];
  sources: { id: string; repository: string; ref: string; commit?: string | null }[];
  warnings: string[];
  refusal?: { code: string; message: string } | null;
  images?: BuildPlanImage[];
  build_secrets?: BuildPlanSecret[];
  inputs?: BuildPlanInput[];
  next_steps?: string[];
}

/** What a build is asked with: the environment whose cluster builds it, and the refs. */
export interface StudioBuildRequest {
  environment_id: string;
  then_deploy?: boolean;
  ref?: string;
  refs?: Record<string, string>;
}

export interface StudioBuildStarted {
  build_id: string;
  run_id: string;
  namespace: string;
}

/** `GET /studio-environments/v1/builds/{id}/images`: one image of a Research build, as Research says it is now. */
export interface ResearchBuildImage {
  app: string;
  image: string;
  name?: string | null;
  research_id?: string | null;
  /** `unknown` when Research could not be asked. */
  status: 'built' | 'building' | 'failed' | 'missing' | 'unknown';
  /** Research's words: why it failed or is missing, or why it could not be asked. */
  message?: string | null;
}

/** `GET /studio-environments/v1/builds/{id}`: one build as Studio keeps it. */
export interface EnvironmentBuild {
  build_id: string;
  where?: string | null;
  status: string;
  failure?: string | null;
  failure_step?: string | null;
  cause?: FailureCause | null;
  /** What it built or asked Research to build, `(app, image)`. */
  images?: { app: string; image: string }[];
  /** Build and run: the environment it deploys itself to once built, then the deployment it started or why not. */
  deploys_to?: string | null;
  deployment_id?: string | null;
  deploy_failure?: string | null;
}

/** The end of each container's log of a deployed release. */
export interface DeploymentLogs {
  containers: ContainerLog[];
}

/** A release as its cluster reports it now. */
export interface DeploymentStatus {
  deployment: Deployment;
  workloads: { name: string; ready: number; desired: number; images: string[] }[];
  hosts: string[];
  /** The containers that cannot start, and why: one line each. Absent from a server before it. */
  problems?: string[];
}

/** The end of one container's log of a deployed release. */
export interface ContainerLog {
  pod: string;
  container: string;
  /** The run before its last restart. */
  previous: boolean;
  text: string;
}

/** One ingested artifact node from `GET /studio-artifact-ingest/v1/nodes`.
 * `value` is the free-form GTS payload (issue/PR/repo fields). */
export interface ArtifactNode {
  type_id: string;
  instance_id: string;
  value: {
    repo?: string;
    external_id?: string;
    number?: number;
    title?: string;
    state?: string;
    author?: string | null;
    body?: string | null;
    url?: string | null;
    labels?: string[];
    source_branch?: string | null;
    target_branch?: string | null;
    merged?: boolean;
    provider?: string;
    full_path?: string;
    // File nodes:
    path?: string;
    sha?: string;
    is_dir?: boolean;
    size?: number | null;
    created_at?: string | null;
    updated_at?: string | null;
    // User nodes:
    login?: string;
    [key: string]: unknown;
  };
}

/** Where a component comes from (ADR-0042): `platform` -- the shared set,
 *  synced once for every organization; `organization` -- the organization's
 *  own catalogue and registry; `project` -- declared in this project's own
 *  repositories. */
export type ComponentTier = "platform" | "organization" | "project";

export interface CatalogNode {
  type_id: string;
  instance_id: string;
  value: {
    /** Whose catalogue it is in (ADR-0042): the platform's, read-only to an
     *  organization, or the organization's own. */
    tier?: ComponentTier;
    /** On a profile: the platform's, with this organization's annotation
     *  laid over it. */
    annotated?: boolean;
    // Gear nodes:
    name?: string;
    kind?: string;
    /** `draft` (a directory of documents, no crate under it) or `published`.
     *  Absent means the scan did not assess this component — a FrontX package
     *  has no crate count, and neither has anything nobody walked. */
    status?: string | null;
    description?: string | null;
    max_version?: string | null;
    newest_version?: string | null;
    max_stable_version?: string | null;
    num_versions?: number | null;
    downloads?: number | null;
    recent_downloads?: number | null;
    repository?: string | null;
    documentation?: string | null;
    homepage?: string | null;
    keywords?: string[];
    categories?: string[];
    // Crate-version nodes:
    crate?: string;
    num?: string;
    yanked?: boolean | null;
    yank_message?: string | null;
    license?: string | null;
    rust_version?: string | null;
    edition?: string | null;
    crate_size?: number | null;
    has_lib?: boolean | null;
    published_by?: string | null;
    created_at?: string | null;
    updated_at?: string | null;
    title?: string;
    [key: string]: unknown;
  };
}

/** Something a product's gears need running beside them. */
export interface ProductTechnology {
  /** `postgres`, `oidc`, `keycloak`, `clickhouse`, ... */
  id: string;
  name: string;
  why: string;
  /** The gears that need it, by crate name. */
  gears: string[];
}

/* ── The envelopes the prototype's client spelled inline ── */

/** `GET /environments`: the organization's environments, and what the caller may do. */
export interface EnvironmentList {
  items: DeployEnvironment[];
  total: number;
  may_manage: boolean;
  /** The clusters its projects may put environments of their own on (ADR-0054). */
  open_clusters?: { connection_ids: string[] };
}

export interface Items<T> {
  items: T[];
}

export interface DeploymentList {
  items: Deployment[];
  total: number;
}

/** A page of a tenant's users, with the cursor to the next. */
export interface UserPage {
  items: User[];
  page_info?: { next_cursor: string | null };
}

/* ── What only a project's Releases reads ── */

/** Which profile of the product an environment runs, and the chart values its release gets there. */
export interface EnvironmentBinding {
  profile: string;
  environment_id: string;
  /** Chart values the release gets there, under what a deploy sets. */
  values?: Record<string, unknown> | null;
}

/** A secret of a project's configuration in an environment: the key only. */
export interface ConfigSecret {
  environment_id: string;
  key: string;
}

/** Where a project's product can be deployed (`GET /targets?project_id=`). */
export interface ProjectTargets {
  organization_id: string;
  project_name: string;
  environments: { environment: DeployEnvironment; namespace: string }[];
  bindings: EnvironmentBinding[];
  /** The secret keys of its configuration, per environment. */
  secrets?: ConfigSecret[];
}

/** What a deploy is asked with (ADR-0048): a build by id, an earlier
 *  deployment again (`redeploy_of`), or an uninstall of the release (`action`). */
export interface DeploymentRequest {
  environment_id: string;
  profile?: string;
  product?: string;
  build?: string;
  redeploy_of?: string;
  action?: "install" | "uninstall";
  /** Install it as a preview (ADR-0055), in a namespace of its own. */
  preview?: { name?: string; ttl_hours?: number };
}

/** A build Studio runs, as its pod shows it now (`GET …/builds/{id}/log`). */
export interface BuildLog {
  build_id: string;
  /** The environment it runs in. */
  environment: string;
  namespace: string;
  /** prepare, build, publish: in the order they run. */
  steps: { step: string; state: "waiting" | "running" | "passed" | "failed" | string; log: string }[];
}

/** A studio-tasks run, as much of it as a deploy's progress reads. */
export interface TaskRun {
  id: string;
  /** `queued` | `running` | `succeeded` | `failed` | `cancelled`. */
  state: string;
  /** The phase the handler last reported; kept after it ends. */
  progress?: string | null;
  /** What the run counted so far (a Research build's `progress`), then its
   *  result; its shape is the task type's. */
  result?: unknown;
  started_at?: string | null;
  finished_at?: string | null;
}

/** A page of artifact nodes (`GET /studio-artifact-ingest/v1/nodes`). */
export interface ArtifactNodePage {
  nodes?: ArtifactNode[];
}

/** The part of `project.config` Releases reads and writes: the CI workflow
 *  that builds the product (ADR-0045). The rest is kept as it is. */
export interface ProjectBuildConfig {
  build?: { repo: string; workflow: string };
  /** The project's repositories (`project.config` `sources[]`). */
  sources?: ProjectConfigSource[];
  [key: string]: unknown;
}

/** One repository of the project, as its config keeps it. */
export interface ProjectConfigSource {
  full_path?: string;
  clone_url?: string;
  connection_id?: string | null;
  branch?: string | null;
  /** A published description goes here: the home repository. */
  publish_here?: boolean;
  [key: string]: unknown;
}

/** One component of an own build (ADR-0054 §7): a repository of the project,
 *  its images and the chart that runs them -- a release of its own. */
export interface OwnBuildComponent {
  /** `full_path` of one of the project's repositories; absent, the home one. */
  source?: string | null;
  images?: OwnBuildImage[];
  chart?: string | null;
  web?: WebApp | null;
}

/** One image of a project's own build (ADR-0054 §7): a Dockerfile of its repository. */
export interface OwnBuildImage {
  /** The application: the chart's values key its image goes under. */
  app: string;
  /** The image's name under the environment's registry. */
  name: string;
  /** From the repository's root. */
  dockerfile: string;
  /** From the repository's root; `.` by default. */
  context?: string | null;
  /** The Dockerfile's `ARG`s. */
  build_args?: Record<string, string>;
  /** The stage of a multi-stage Dockerfile; the last when absent. */
  target?: string | null;
  /** Secrets the Dockerfile reads while it builds: id -> configuration secret key. */
  build_secrets?: Record<string, string>;
  repository_path?: string | null;
  tag_path?: string | null;
  image_path?: string | null;
  secret_name_path?: string | null;
  secret_keys_path?: string | null;
}

/** How a project builds (`GET/PUT …/project-build`): `gears`, from its
 *  product description, or `own`, its repository's Dockerfiles and chart. */
export interface ProjectBuild {
  kind: 'gears' | 'own' | string;
  images?: OwnBuildImage[];
  /** For `own`: the chart's folder in the repository. */
  chart?: string | null;
  /** For `own`: BuildKit's state kept on a claim between builds. */
  cache?: { size?: string | null; storage_class?: string | null } | null;
  /** For `own` with no chart: how Studio's default chart runs the one image. */
  web?: WebApp | null;
  /** For `own`: every component, one per repository it builds from. When
   *  sent (not empty) it is the whole build; an answer always lists them and
   *  repeats the first in `images`, `chart` and `web`. */
  components?: OwnBuildComponent[];
}

/** A build arg a Dockerfile declares without a default and uses. */
export interface RequiredBuildArg {
  name: string;
  /** What the Dockerfile says of it: its error when missing, else a comment. */
  comment?: string | null;
  /** The Dockerfile refuses to build without it. */
  enforced?: boolean;
}

/** One Dockerfile of the repository, as Studio read it. */
export interface DetectedDockerfile {
  path: string;
  stages?: string[];
  port?: number | null;
  user?: string | null;
  run_as_user?: number | null;
  health_path?: string | null;
  required_args?: RequiredBuildArg[];
}

/** An own build proposed from the repository (`GET …/project-build/detected`); nothing saved. */
export interface DetectedBuild {
  /** `kind: own`, ready to save once `required_args` have values; absent without a Dockerfile. */
  build?: ProjectBuild | null;
  required_args?: RequiredBuildArg[];
  /** Every Dockerfile found, the proposed one first. */
  dockerfiles?: DetectedDockerfile[];
  notes?: string[];
}

/** Studio's default chart for an own build that names no chart. */
export interface WebApp {
  port?: number | null;
  health_path?: string | null;
  writable_paths?: string[] | null;
  run_as_user?: number | null;
  read_only_root_filesystem?: boolean | null;
  resources?: unknown;
  env?: Record<string, string> | null;
}

/** One thing a file said that a part of the build plan rests on. */
export interface BuildEvidence {
  path: string;
  says: string;
}

/** A question the plan could not answer from the repository's files. */
export interface BuildQuestion {
  /** A build arg's name, or `health_path`. */
  key: string;
  kind: 'build_arg' | 'health_path';
  prompt: string;
  default?: string | null;
  required: boolean;
}

/** A Dockerfile Studio generated for a part that has none. */
export interface GeneratedDockerfile {
  recipe: string;
  dockerfile: string;
  dockerignore?: string | null;
  edited: boolean;
  /** The text Studio generated, when `dockerfile` is a saved edit: what a reset goes back to. */
  studio_dockerfile?: string | null;
}

/** One deployable part of the project's repositories (ADR-0089). */
export interface BuildPart {
  id: string;
  repository: string;
  source?: string | null;
  dir: string;
  recipe: 'dockerfile' | 'static-web' | 'dotnet-service' | 'node-service' | 'go-service' | 'rust-service' | 'python-service';
  supported: boolean;
  reason?: string | null;
  confidence: 'high' | 'medium' | 'low';
  included: boolean;
  evidence: BuildEvidence[];
  questions: BuildQuestion[];
  notes: string[];
  filter?: string | null;
  toolchain: { tool: string; version: string }[];
  steps: string[];
  output: { kind: 'container-image' | 'static-bundle-image' | 'none'; image?: string | null };
  consumers: BuildEvidence[];
  dockerfile?: string | null;
  context?: string | null;
  target?: string | null;
  generated?: GeneratedDockerfile | null;
  build_args: Record<string, string>;
  chart?: string | null;
  web?: WebApp | null;
}

/** Where builds run or publish: an environment (its cluster, its registry) or the repository's CI. */
export interface BuildPlace {
  kind: 'environment' | 'ci';
  environment_id?: string | null;
}

/** What a person changed of one part of the plan. */
export interface PartOverride {
  id: string;
  exclude?: boolean | null;
  build_args?: Record<string, string>;
  health_path?: string | null;
  dockerfile?: string | null;
}

/** The chosen half of the project's build: kept apart from the derived plan. */
export interface BuildConfiguration {
  build_on?: BuildPlace | null;
  publish_to?: BuildPlace | null;
  parts?: PartOverride[];
}

/** The Build tab (`GET …/build-setup`): the plan derived from the repositories, and its configuration. */
export interface BuildSetupView {
  parts: BuildPart[];
  configuration: BuildConfiguration;
  stale_parts: string[];
  open_questions: { part: string; key: string }[];
  build?: ProjectBuild | null;
  /** `{registry}/{project}/{image}:sha-{commit12}`. */
  image_reference: string;
  notes: string[];
  /** The `build_on` kind the project builds on while it chose none (the organization's CI). */
  build_on_default?: string;
}

/** What Project › Settings' build section reads of the project's own settings (`ProjectSettingsDto`). */
export interface ProjectArchiveState {
  /** Read only: every write refused with `PROJECT_ARCHIVED` until restored. Absent from a server before archiving. */
  archived?: boolean;
}

/* ── Build outputs and their reviewed downloads (#1306) ── */

/** One file of a release (`OutputAssetDto`, studio-artifact-ingest). */
export interface BuildOutputAsset {
  /** What `asset` names in a download request. */
  id: string;
  name: string;
  size: number | null;
  content_type: string | null;
  download_count: number | null;
}

/** What a build produced (`OutputDto`): a file a CI run kept, or a release with its files. */
export interface BuildOutput {
  id: string;
  kind: 'build_artifact' | 'release' | string;
  repo?: string | null;
  repo_full_path?: string | null;
  title: string;
  size_in_bytes?: number | null;
  /** The provider no longer keeps the artifact. */
  expired: boolean;
  run?: string | null;
  branch?: string | null;
  sha?: string | null;
  tag?: string | null;
  draft: boolean;
  prerelease: boolean;
  url?: string | null;
  assets: BuildOutputAsset[];
  created_at?: string | null;
  expires_at?: string | null;
}

/** `GET /studio-artifact-ingest/v1/outputs`. */
export interface BuildOutputList {
  items: BuildOutput[];
  total?: number;
}

/** The caller's download request (`DownloadDto`, studio-theia), as this screen reads it. */
export interface OutputDownloadRequest {
  id: string;
  project_id: string;
  /** `pending`, `approved`, `declined` or `served`. */
  state: 'pending' | 'approved' | 'declined' | 'served';
  output_id?: string | null;
  asset?: string | null;
  /** The reviewer's note, a decline's reason. */
  note: string | null;
  /** RFC 3339: until when an approved one may be fetched. */
  expires_at: string | null;
}

/** `GET /studio-theia/v1/transfers/downloads`. */
export interface OutputDownloadRequestList {
  items: OutputDownloadRequest[];
}

/** The deployment's edition, as far as this screen reads it (`GET /studio-kits/v1/edition`). */
export interface EditionGuarantees {
  edition: string;
  /** What the core guarantees here, such as `transfers-reviewed`. */
  guarantees: string[];
}
