// @vitest-environment node
import { describe, expect, it } from "vitest";

import type { DetectedBuild, ProjectBuild } from "../api/types";
import {
  DEFAULT_CACHE_GIB,
  answersOf,
  argOf,
  bindingHost,
  buildOf,
  detectedBuildOf,
  detectedForm,
  emptyComponent,
  emptyImage,
  formOf,
  homeSource,
  unusedSources,
  gibOf,
  isAddressArg,
  isOwnBuild,
  withArgs,
} from "./project-build";

/** What `…/project-build/detected` answers for cfabric/frontx-showcase. */
const showcase: DetectedBuild = {
  build: {
    kind: "own",
    images: [{ app: "site", name: "frontx-showcase", dockerfile: "Dockerfile", context: ".", build_args: {} }],
    chart: null,
    web: { port: 8080, health_path: "/", writable_paths: [], run_as_user: 10001, read_only_root_filesystem: false },
    cache: null,
  },
  required_args: [{ name: "SITE_ORIGIN", comment: "SITE_ORIGIN is required", enforced: true }],
  dockerfiles: [{ path: "Dockerfile", port: 8080, user: "site", run_as_user: 10001, health_path: "/" }],
  notes: [],
};

describe("the build Studio read from the Dockerfile", () => {
  it("finds a binding's host and says which args are addresses", () => {
    expect(bindingHost([{ profile: "p", environment_id: "e" }, { profile: "p", environment_id: "f", values: { host: " a.example " } }])).toBe(
      "a.example"
    );
    expect(bindingHost(undefined)).toBe("");
    expect(isAddressArg("SITE_ORIGIN")).toBe(true);
    expect(isAddressArg("API_BASE_URL")).toBe(true);
    expect(isAddressArg("CRATE")).toBe(false);
    expect(isAddressArg("URLS_FILE")).toBe(false);
  });

  it("prefills an address arg with the host, and nothing else", () => {
    expect(answersOf(showcase, "site.example.org")).toEqual({ SITE_ORIGIN: "https://site.example.org" });
    expect(answersOf(showcase, "")).toEqual({ SITE_ORIGIN: "" });
    expect(answersOf({ ...showcase, required_args: [{ name: "CRATE" }] }, "h")).toEqual({ CRATE: "" });
  });

  it("refuses to save until an enforced arg has a value, then saves the whole build", () => {
    const blank = detectedForm(showcase, answersOf(showcase, ""));
    // A blank answer adds no row: no empty build arg is sent.
    expect(blank.images[0].args).toEqual([]);
    expect(detectedBuildOf(blank, showcase.required_args).problem).toEqual({
      key: "build_setup_need_arg",
      params: { arg: "SITE_ORIGIN" },
    });
    const filled = withArgs(blank, { SITE_ORIGIN: "https://site.example.org" });
    expect(argOf(filled, "SITE_ORIGIN")).toBe("https://site.example.org");
    const r = detectedBuildOf(filled, showcase.required_args);
    expect(r.problem).toBeNull();
    expect(r.build).toEqual({
      kind: "own",
      images: [
        {
          app: "site",
          name: "frontx-showcase",
          dockerfile: "Dockerfile",
          context: ".",
          build_args: { SITE_ORIGIN: "https://site.example.org" },
          target: null,
        },
      ],
      chart: null,
      web: { port: 8080, health_path: "/", writable_paths: [], run_as_user: 10001, read_only_root_filesystem: false },
      cache: null,
    });
    // Cleared again, its row goes.
    expect(withArgs(filled, { SITE_ORIGIN: "  " }).images[0].args).toEqual([]);
  });

  it("starts an empty form when nothing was proposed", () => {
    expect(detectedForm({ build: null }, {})).toEqual(formOf(null));
  });
});

const learn: ProjectBuild = {
  kind: "own",
  images: [
    {
      app: "preview",
      name: "learn-preview",
      dockerfile: "deploy/glasshouse/Dockerfile",
      context: ".",
      build_args: { APP: "learner-app", RUN_TESTS: "0" },
      build_secrets: { npmrc: "NPMRC" },
      repository_path: "preview.image.repository",
    },
  ],
  chart: "deploy/glasshouse/chart",
  cache: { size: "20Gi", storage_class: "cinder-postgres" },
};

describe("project build", () => {
  it("tells an own build from one on gears", () => {
    expect(isOwnBuild(learn)).toBe(true);
    expect(isOwnBuild({ kind: "gears", images: [] })).toBe(false);
    expect(isOwnBuild(null)).toBe(false);
  });

  it("starts a form on gears with one empty image and no cache", () => {
    const f = formOf({ kind: "gears" });
    expect(f.images).toEqual([emptyImage()]);
    expect(f.chart).toBe("");
    expect(f.cache).toBe(false);
    expect(f.cacheSize).toBe(DEFAULT_CACHE_GIB);
  });

  it("round-trips an own build, keeping the fields the form does not show", () => {
    const f = formOf(learn);
    expect(f.images[0].args).toEqual([
      { key: "APP", value: "learner-app" },
      { key: "RUN_TESTS", value: "0" },
    ]);
    expect(f.cacheSize).toBe("20");
    expect(f.storageClass).toBe("cinder-postgres");
    const out = buildOf(f);
    expect(out.problem).toBeNull();
    expect(out.build).toEqual({
      kind: "own",
      images: [{ ...learn.images![0], target: null }],
      chart: "deploy/glasshouse/chart",
      cache: { size: "20Gi", storage_class: "cinder-postgres" },
    });
  });

  it("reads a size in Gi as the number typed", () => {
    expect(gibOf("50Gi")).toBe("50");
    expect(gibOf(" 7 gi")).toBe("7");
    expect(gibOf("1Ti")).toBe("1Ti");
    expect(gibOf(null)).toBe("");
  });

  it("trims, drops empty arg rows, defaults the context and leaves the cache out when off", () => {
    const f = formOf(learn);
    f.images[0] = { ...f.images[0], app: " web ", context: " ", target: " runtime ", args: [{ key: "", value: "" }, { key: "A", value: "1" }] };
    f.cache = false;
    const out = buildOf(f);
    expect(out.build?.images?.[0]).toMatchObject({ app: "web", context: ".", target: "runtime", build_args: { A: "1" } });
    expect(out.build?.cache).toBeNull();
  });

  it("says the first thing missing, by image", () => {
    const base = formOf(learn);
    const with_ = (patch: Partial<typeof base.images[0]>) => ({ ...base, images: [base.images[0], { ...base.images[0], ...patch }] });
    expect(buildOf({ ...base, images: [] }).problem).toEqual({ key: "build_setup_need_image" });
    expect(buildOf(with_({ app: "" })).problem).toEqual({ key: "build_setup_need_app", params: { image: 2 } });
    expect(buildOf(with_({ name: " " })).problem?.key).toBe("build_setup_need_name");
    expect(buildOf(with_({ dockerfile: "" })).problem?.key).toBe("build_setup_need_dockerfile");
    expect(buildOf(with_({ args: [{ key: "", value: "x" }] })).problem?.key).toBe("build_setup_arg_no_name");
    expect(buildOf(with_({ args: [{ key: "A", value: "1" }, { key: "A ", value: "2" }] })).problem).toEqual({
      key: "build_setup_arg_twice",
      params: { image: 2, arg: "A" },
    });
    expect(buildOf({ ...base, chart: " ", images: [base.images[0], base.images[0]] }).problem?.key).toBe(
      "build_setup_default_chart_one_image",
    );
    expect(buildOf({ ...base, cacheSize: "20Gi" }).problem?.key).toBe("build_setup_cache_size_bad");
  });

  it("builds with Studio's default chart when no chart is named", () => {
    const base = formOf(learn);
    const form = { ...base, chart: "", web: { ...base.web, port: "8080", writablePaths: "/data, /config", runAsUser: "10001", readOnlyRoot: true } };
    const r = buildOf(form);
    expect(r.problem).toBeNull();
    expect(r.build?.chart).toBeNull();
    expect(r.build?.web).toMatchObject({ port: 8080, writable_paths: ["/data", "/config"], run_as_user: 10001, read_only_root_filesystem: true });
    expect(formOf(r.build).web.writablePaths).toBe("/data, /config");
    expect(buildOf({ ...form, web: { ...form.web, port: "http" } }).problem?.key).toBe("build_setup_port_bad");
  });
});

describe("a build of several repositories", () => {
  const sources = [
    { full_path: "acme/web", connection_id: "c1" },
    { full_path: "acme/api", connection_id: "c2" },
    { full_path: "acme/docs" },
  ];
  const image = (app: string) => ({ app, name: `${app}-image`, dockerfile: "Dockerfile", context: ".", build_args: {} });
  const two: ProjectBuild = {
    kind: "own",
    components: [
      { source: null, images: [image("web")], chart: "deploy/chart" },
      { source: "acme/api", images: [image("api")], chart: null, web: { port: 5000 } },
    ],
    cache: null,
  };

  it("names the home repository as the server does", () => {
    expect(homeSource(sources)).toBe("acme/web");
    expect(homeSource([{ full_path: "a/x" }, { full_path: "a/y", publish_here: true }])).toBe("a/y");
    expect(homeSource([])).toBe("");
  });

  it("reads each component into the form and saves them back as components", () => {
    const form = formOf(two);
    expect(form.source).toBe("");
    expect(form.chart).toBe("deploy/chart");
    expect(form.more).toHaveLength(1);
    expect(form.more[0].source).toBe("acme/api");
    expect(form.more[0].web.port).toBe("5000");
    expect(unusedSources(form, sources)).toEqual(["acme/docs"]);
    const r = buildOf(form);
    expect(r.problem).toBeNull();
    expect(r.build?.images).toBeUndefined();
    expect(r.build?.components?.map((c) => c.source)).toEqual([null, "acme/api"]);
    expect(r.build?.components?.[1].web?.port).toBe(5000);
  });

  it("keeps the one-repository shape when only the home repository builds", () => {
    const r = buildOf(formOf({ ...two, components: [two.components![0]] }));
    expect(r.build?.components).toBeUndefined();
    expect(r.build?.chart).toBe("deploy/chart");
    expect(r.build?.images?.[0].app).toBe("web");
  });

  it("asks for each further component's repository, once each", () => {
    const form = formOf(two);
    expect(buildOf({ ...form, more: [...form.more, emptyComponent("")] }).problem).toEqual({
      key: "build_setup_need_source",
      params: { component: 3 },
    });
    expect(buildOf({ ...form, more: [...form.more, { ...form.more[0] }] }).problem?.key).toBe("build_setup_source_twice");
    // Images are numbered across the build.
    const blank = { ...form, more: [{ ...form.more[0], images: [{ ...emptyImage(), name: "x" }] }] };
    expect(buildOf(blank).problem).toEqual({ key: "build_setup_need_app", params: { image: 2 } });
  });
});
