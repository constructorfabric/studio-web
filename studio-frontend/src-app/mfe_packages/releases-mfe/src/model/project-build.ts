/* How a project builds (ADR-0054 §7), as Releases' Build setup edits it:
 * on gears from its product description, or from the repository's own
 * Dockerfiles and Helm chart. The form's shape and the build it saves, kept
 * apart from the React for their tests. The server checks every rule again
 * (names, paths, build args, cache size) and says what it refused. */

import type {
  DetectedBuild,
  EnvironmentBinding,
  OwnBuildComponent,
  OwnBuildImage,
  ProjectBuild,
  ProjectConfigSource,
  RequiredBuildArg,
  WebApp,
} from "../api/types";

/** Where a repository usually keeps its own build, offered to fill the form from. */
export const DEFAULT_BUILD_FILE = "deploy/glasshouse/studio/project-build.json";

/** The cache size a new cache starts with, in GiB (the server's default). */
export const DEFAULT_CACHE_GIB = "50";

/** One build arg as a row of the form. */
export interface ArgRow {
  key: string;
  value: string;
}

/** What of an image the form does not show: kept as it was and saved back. */
export type KeptImageFields = Omit<OwnBuildImage, "app" | "name" | "dockerfile" | "context" | "target" | "build_args">;

/** One image as the form edits it. */
export interface ImageForm {
  app: string;
  name: string;
  dockerfile: string;
  context: string;
  target: string;
  args: ArgRow[];
  kept: KeptImageFields;
}

/** Studio's default chart as the form edits it (no chart in the repository). */
export interface WebForm {
  port: string;
  healthPath: string;
  /** Comma-separated: `/data, /config`. */
  writablePaths: string;
  runAsUser: string;
  readOnlyRoot: boolean;
  /** What of `web` the form does not show (resources, env): saved back. */
  kept: Omit<WebApp, "port" | "health_path" | "writable_paths" | "run_as_user" | "read_only_root_filesystem">;
}

export function emptyWeb(): WebForm {
  return { port: "8080", healthPath: "/", writablePaths: "", runAsUser: "", readOnlyRoot: false, kept: {} };
}

function webForm(w: WebApp | null | undefined): WebForm {
  if (!w) return emptyWeb();
  const { port, health_path, writable_paths, run_as_user, read_only_root_filesystem, ...kept } = w;
  return {
    port: port != null ? String(port) : "8080",
    healthPath: health_path ?? "/",
    writablePaths: (writable_paths ?? []).join(", "),
    runAsUser: run_as_user != null ? String(run_as_user) : "",
    readOnlyRoot: !!read_only_root_filesystem,
    kept,
  };
}

/** What one repository of the project contributes: its images and the
 *  chart that runs them (a release of its own). */
export interface ComponentForm {
  /** `full_path` of the repository; '' is the project's home repository. */
  source: string;
  images: ImageForm[];
  /** Blank: Studio's default chart runs the one image ([`WebForm`]). */
  chart: string;
  web: WebForm;
}

/** The own build as the form edits it: its first component in place (the
 *  only one of a project with one repository), then each further one. */
export interface BuildForm extends ComponentForm {
  /** The components after the first, one per further repository. */
  more: ComponentForm[];
  cache: boolean;
  /** Whole GiB, as typed. */
  cacheSize: string;
  storageClass: string;
}

/** Why the form cannot be saved yet: a dictionary key and its words. */
export interface FormProblem {
  key: string;
  params?: Record<string, string | number>;
}

/** Whether the project builds from its repository's own Dockerfiles. */
export function isOwnBuild(b: ProjectBuild | null | undefined): boolean {
  return b?.kind === "own" && componentsOf(b).some((c) => (c.images?.length ?? 0) > 0);
}

/** Every component of a build: its `components`, else the one its flat
 *  fields describe (a build saved before components). */
export function componentsOf(b: ProjectBuild | null | undefined): OwnBuildComponent[] {
  if (!b || b.kind !== "own") return [];
  if (b.components?.length) return b.components;
  return [{ source: null, images: b.images ?? [], chart: b.chart ?? null, web: b.web ?? null }];
}

/** The repositories of the project, by `full_path`, in the config's order. */
export function sourcePaths(sources: ProjectConfigSource[] | null | undefined): string[] {
  return (sources ?? []).map((s) => (s.full_path ?? "").trim()).filter(Boolean);
}

/** The home repository: the one marked `publish_here`, else the first read
 *  through a connection, else the first -- the server's rule. '' for none. */
export function homeSource(sources: ProjectConfigSource[] | null | undefined): string {
  const list = (sources ?? []).filter((s) => (s.full_path ?? "").trim());
  const home = list.find((s) => s.publish_here) ?? list.find((s) => !!s.connection_id) ?? list[0];
  return (home?.full_path ?? "").trim();
}

/** The repositories no component of `form` builds from yet. */
export function unusedSources(form: BuildForm, sources: ProjectConfigSource[] | null | undefined): string[] {
  const home = homeSource(sources).toLowerCase();
  const used = new Set(
    [form, ...form.more].map((c) => (c.source.trim() || home).toLowerCase())
  );
  return sourcePaths(sources).filter((p) => !used.has(p.toLowerCase()));
}

/** A new component for repository `source`: one empty image. */
export function emptyComponent(source: string): ComponentForm {
  return { source, images: [emptyImage()], chart: "", web: emptyWeb() };
}

export function emptyImage(): ImageForm {
  return { app: "", name: "", dockerfile: "Dockerfile", context: ".", target: "", args: [], kept: {} };
}

/** `20Gi` as the form shows it: `20`; anything else as written. */
export function gibOf(size: string | null | undefined): string {
  const s = (size ?? "").trim();
  const m = /^(\d+)\s*Gi$/i.exec(s);
  return m ? m[1] : s;
}

function imageForm(i: OwnBuildImage): ImageForm {
  const { app, name, dockerfile, context, target, build_args, ...kept } = i;
  return {
    app: app ?? "",
    name: name ?? "",
    dockerfile: dockerfile ?? "",
    context: context ?? ".",
    target: target ?? "",
    args: Object.entries(build_args ?? {}).map(([key, value]) => ({ key, value: String(value) })),
    kept,
  };
}

function componentForm(c: OwnBuildComponent): ComponentForm {
  return {
    source: c.source ?? "",
    images: (c.images ?? []).map(imageForm),
    chart: c.chart ?? "",
    web: webForm(c.web),
  };
}

/** The form for a build: its own build's fields, or one empty image to start from. */
export function formOf(b: ProjectBuild | null | undefined): BuildForm {
  if (!isOwnBuild(b)) {
    return { ...emptyComponent(""), more: [], cache: false, cacheSize: DEFAULT_CACHE_GIB, storageClass: "" };
  }
  const [first, ...rest] = componentsOf(b).map(componentForm);
  return {
    ...first,
    more: rest,
    cache: !!b!.cache,
    cacheSize: b!.cache ? gibOf(b!.cache.size) || DEFAULT_CACHE_GIB : DEFAULT_CACHE_GIB,
    storageClass: b!.cache?.storage_class ?? "",
  };
}

/** The build the form saves, or the first thing missing from it. What the
 *  server alone can judge (a values key, an image name, a Dockerfile stage)
 *  it refuses with its own words. */
export function buildOf(form: BuildForm): { build: ProjectBuild; problem: null } | { build: null; problem: FormProblem } {
  const all = [form, ...form.more];
  const components: OwnBuildComponent[] = [];
  const seen = new Set<string>();
  // Images are numbered across the whole build, as the form shows them.
  let offset = 0;
  for (const [n, c] of all.entries()) {
    const source = c.source.trim();
    if (n > 0 && !source) return { build: null, problem: { key: "build_setup_need_source", params: { component: n + 1 } } };
    const key = source.toLowerCase();
    if (seen.has(key)) return { build: null, problem: { key: "build_setup_source_twice", params: { source: source || "—" } } };
    seen.add(key);
    const out = componentOf(c, offset);
    if (out.problem) return { build: null, problem: out.problem };
    components.push({ ...out.component, source: source || null });
    offset += c.images.length;
  }
  let cache: ProjectBuild["cache"] = null;
  if (form.cache) {
    const gib = form.cacheSize.trim();
    if (!/^\d+$/.test(gib)) return { build: null, problem: { key: "build_setup_cache_size_bad" } };
    cache = { size: `${Number(gib)}Gi`, storage_class: form.storageClass.trim() || null };
  }
  // One component of the home repository keeps the shape every build had.
  if (components.length === 1 && !components[0].source) {
    const [{ images, chart, web }] = components;
    const build: ProjectBuild = chart ? { kind: "own", images, chart, cache } : { kind: "own", images, chart: null, web, cache };
    return { build, problem: null };
  }
  return { build: { kind: "own", components, cache }, problem: null };
}

/** One component as it is saved, or the first thing missing from it; its
 *  images are numbered from `offset + 1`. */
function componentOf(
  form: ComponentForm,
  offset: number
): { component: OwnBuildComponent; problem: null } | { component: null; problem: FormProblem } {
  if (form.images.length === 0) return { component: null, problem: { key: "build_setup_need_image" } };
  const images: OwnBuildImage[] = [];
  for (const [n, i] of form.images.entries()) {
    const at = { image: offset + n + 1 };
    if (!i.app.trim()) return { component: null, problem: { key: "build_setup_need_app", params: at } };
    if (!i.name.trim()) return { component: null, problem: { key: "build_setup_need_name", params: at } };
    if (!i.dockerfile.trim()) return { component: null, problem: { key: "build_setup_need_dockerfile", params: at } };
    const args: Record<string, string> = {};
    for (const row of i.args) {
      const key = row.key.trim();
      if (!key && !row.value.trim()) continue;
      if (!key) return { component: null, problem: { key: "build_setup_arg_no_name", params: at } };
      if (key in args) return { component: null, problem: { key: "build_setup_arg_twice", params: { ...at, arg: key } } };
      args[key] = row.value;
    }
    images.push({
      ...i.kept,
      app: i.app.trim(),
      name: i.name.trim(),
      dockerfile: i.dockerfile.trim(),
      context: i.context.trim() || ".",
      build_args: args,
      target: i.target.trim() || null,
    });
  }
  const chart = form.chart.trim();
  let web: WebApp | null = null;
  if (!chart) {
    // Studio's default chart runs exactly one image.
    if (images.length !== 1) return { component: null, problem: { key: "build_setup_default_chart_one_image" } };
    const w = form.web;
    const port = w.port.trim();
    if (port && !/^\d+$/.test(port)) return { component: null, problem: { key: "build_setup_port_bad" } };
    const user = w.runAsUser.trim();
    if (user && !/^\d+$/.test(user)) return { component: null, problem: { key: "build_setup_user_bad" } };
    const paths = w.writablePaths
      .split(",")
      .map((p) => p.trim())
      .filter(Boolean);
    web = {
      ...w.kept,
      port: port ? Number(port) : null,
      health_path: w.healthPath.trim() || null,
      writable_paths: paths,
      run_as_user: user ? Number(user) : null,
      read_only_root_filesystem: w.readOnlyRoot,
    };
  }
  const component: OwnBuildComponent = chart ? { images, chart } : { images, chart: null, web };
  return { component, problem: null };
}

// ── The short way: what Studio read from the repository's Dockerfile ────────

/** The host an environment binding of the project serves at (`values.host`),
 *  the first one set; '' when none is. */
export function bindingHost(bindings: EnvironmentBinding[] | null | undefined): string {
  for (const b of bindings ?? []) {
    const host = b.values?.host;
    if (typeof host === "string" && host.trim()) return host.trim();
  }
  return "";
}

/** A build arg that names an address (`SITE_ORIGIN`, `PUBLIC_URL`, `API_BASE_URL`). */
export function isAddressArg(name: string): boolean {
  return /(^|_)(ORIGIN|URL)$/.test(name.toUpperCase());
}

/** The first answers to the args the Dockerfile needs: what the proposal
 *  already sets, else `https://<host>` for an address arg when a binding's
 *  host is known, else blank. */
export function answersOf(d: DetectedBuild | null | undefined, host: string): Record<string, string> {
  const set = d?.build?.images?.[0]?.build_args ?? {};
  const out: Record<string, string> = {};
  for (const a of d?.required_args ?? []) {
    out[a.name] = set[a.name] ?? (host && isAddressArg(a.name) ? `https://${host}` : "");
  }
  return out;
}

/** The form the proposal fills, its first image's args set to `answers`;
 *  an empty form when nothing was proposed. */
export function detectedForm(d: DetectedBuild | null | undefined, answers: Record<string, string>): BuildForm {
  const form = formOf(d?.build ?? null);
  return d?.build ? withArgs(form, answers) : form;
}

/** `form` with its first image's args set to `answers`: each row kept in
 *  place when it is there, else added; a blank answer drops its row, so no
 *  empty build arg is sent. */
export function withArgs(form: BuildForm, answers: Record<string, string>): BuildForm {
  const [first, ...rest] = form.images;
  if (!first) return form;
  const args = first.args
    .map((r) => (r.key in answers ? { ...r, value: answers[r.key] } : r))
    .filter((r) => !(r.key in answers) || r.value.trim() !== "");
  for (const [key, value] of Object.entries(answers)) {
    if (value.trim() && !args.some((r) => r.key === key)) args.push({ key, value });
  }
  return { ...form, images: [{ ...first, args }, ...rest] };
}

/** The value the form's first image gives build arg `name`; '' when none. */
export function argOf(form: BuildForm, name: string): string {
  return form.images[0]?.args.find((r) => r.key === name)?.value ?? "";
}

/** The build the short way saves: [`buildOf`], once every arg the
 *  Dockerfile refuses to build without has a value. */
export function detectedBuildOf(
  form: BuildForm,
  required: RequiredBuildArg[] | null | undefined
): ReturnType<typeof buildOf> {
  for (const a of required ?? []) {
    if (a.enforced && !argOf(form, a.name).trim()) {
      return { build: null, problem: { key: "build_setup_need_arg", params: { arg: a.name } } };
    }
  }
  return buildOf(form);
}
