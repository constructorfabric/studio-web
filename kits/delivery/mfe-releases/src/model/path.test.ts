import { describe, expect, it } from "vitest";
import type { DeployEnvironment } from "../api/types";
import {
  codeMovedOn,
  deploymentFromSearch,
  sameCommit,
  intentOf,
  researchEnvironmentFor,
  researchEnvironmentInput,
  researchEnvironmentName,
  researchEnvironmentStale,
  pickableResearchProjects,
} from "./path";

describe("what a step's action does", () => {
  it("opens the screen, tab, dialog or deploy it names", () => {
    expect(intentOf({ kind: "open_sources" })).toEqual({ kind: "screen", route: "/projects/sources" });
    expect(intentOf({ kind: "open_product" })).toEqual({ kind: "screen", route: "/product" });
    expect(intentOf({ kind: "open_gear", gear: "billing" })).toEqual({ kind: "screen", route: "/product" });
    expect(intentOf({ kind: "build" })).toEqual({ kind: "tab", tab: "build" });
    expect(intentOf({ kind: "deploy", environment_id: "e1" })).toEqual({ kind: "deploy", environmentId: "e1", research: false });
    expect(intentOf({ kind: "choose_hardware" })).toEqual({ kind: "deploy", environmentId: null, research: true });
    expect(intentOf({ kind: "provide_secret", key: "SMTP_PASSWORD" })).toEqual({ kind: "tab", tab: "deploy" });
    expect(intentOf({ kind: "sign_in" })).toEqual({ kind: "screen", route: "/connections" });
    expect(intentOf({ kind: "open_log" }, "d1")).toEqual({ kind: "deployment", id: "d1" });
    expect(intentOf({ kind: "open_app", url: "https://shop.example" })).toEqual({ kind: "url", url: "https://shop.example" });
    expect(intentOf({ kind: "something_new" })).toEqual({ kind: "none" });
  });
});

describe("the deploy the address names", () => {
  it("is read from the Inbox's link, and nothing else is taken for one", () => {
    const id = "0b1f5c2a-6f0e-4d7e-9a43-2f5e8c1d9b10";
    expect(deploymentFromSearch(`?screen=releases;org=o;project=p&deployment=${id}`)).toBe(id);
    expect(deploymentFromSearch("?screen=releases;org=o;project=p")).toBeNull();
    expect(deploymentFromSearch("?deployment=<script>")).toBeNull();
  });
});

describe("the Research target", () => {
  const env = (over: Partial<DeployEnvironment>): DeployEnvironment => ({
    id: "e",
    name: "Research",
    description: "",
    kind: "research",
    connection_id: "c",
    registry: "",
    namespace_pattern: "",
    database: "none",
    protected: false,
    ...over,
  } as DeployEnvironment);

  it("reuses the one environment of a Research project, whatever its hardware or name", () => {
    const envs = [
      env({ id: "org", research_project: "rp" }),
      env({ id: "a", name: "research-ml-team-71c6fd", research_project: "rp", research_hardware: "gpu", project_id: "p1" }),
      env({ id: "b", research_project: "other", project_id: "p1" }),
    ];
    expect(researchEnvironmentFor(envs, "rp")?.id).toBe("a");
    expect(researchEnvironmentFor(envs, "other")?.id).toBe("b");
    expect(researchEnvironmentFor([envs[0]], "rp")?.id).toBe("org");
    expect(researchEnvironmentFor(envs, "none")).toBeUndefined();
  });

  it("is changed, not forked, for another hardware or sign-in", () => {
    const own = env({ id: "a", research_project: "rp", research_hardware: "gpu", connection_id: "c1", project_id: "p1" });
    expect(researchEnvironmentStale(own, "c1", "gpu")).toBe(false);
    expect(researchEnvironmentStale(own, "c1", null)).toBe(true);
    expect(researchEnvironmentStale(own, "c2", "gpu")).toBe(true);
    // The organization's is not the project's to change.
    expect(researchEnvironmentStale({ ...own, project_id: null }, "c2", null)).toBe(false);
  });

  it("makes one on the caller's own sign-in otherwise", () => {
    const input = researchEnvironmentInput("conn", { id: "rp", name: "ML team" }, "");
    expect(input).toMatchObject({ kind: "research", connection_id: "conn", research_project: "rp", research_hardware: null, name: "research-ml-team" });
  });

  it("names it as the server takes an environment name, without the hardware", () => {
    const dns = /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/;
    expect(researchEnvironmentName({ id: "8fae8371", name: "Example project" })).toBe("research-example-project");
    expect(researchEnvironmentName({ id: "8fae8371", name: "Example project" }, ["research-example-project"])).toBe(
      "research-example-project-8fae83",
    );
    expect(researchEnvironmentName({ id: "8FAE8371", name: "" })).toBe("research-8fae8371");
    expect(researchEnvironmentName({ id: "x", name: "Проект" })).toBe("research-x");
    const long = researchEnvironmentName({ id: "abcdef12", name: "a".repeat(80) }, ["research-" + "a".repeat(54)]);
    expect(long.length).toBeLessThanOrEqual(63);
    expect(long).toMatch(dns);
  });

  it("lists the Research projects whose Deployment is on first", () => {
    const projects = [
      { id: "off", deployment_enabled: false },
      { id: "on", deployment_enabled: true },
      { id: "unknown" },
    ];
    expect(pickableResearchProjects(projects).map((p) => p.id)).toEqual(["on", "unknown", "off"]);
  });
});

describe("the code moved on since a build", () => {
  const tip = { branch: "main", commit: "abc1234def56", behind: [{ commit: "c3f4137e162a", commits: 3 }, { commit: "0000000aaaa", commits: 0 }] };

  it("counts the commits a build lacks, and is quiet for the tip or an unknown tip", () => {
    expect(codeMovedOn(tip, "c3f4137e162a00ff")).toEqual({ commits: 3 });
    expect(codeMovedOn(tip, "abc1234")).toBeNull();
    expect(codeMovedOn(tip, "0000000aaaa")).toBeNull();
    expect(codeMovedOn(tip, "1111111bbbb")).toEqual({ commits: null });
    expect(codeMovedOn(null, "c3f4137e162a")).toBeNull();
    expect(codeMovedOn(tip, null)).toBeNull();
    expect(sameCommit("abc", "abcdef0")).toBe(false);
  });

  it("starts a new release from a build action that names the tip", () => {
    expect(intentOf({ kind: "build", commit: "abc1234def56" })).toEqual({ kind: "release" });
    expect(intentOf({ kind: "build", commit: null })).toEqual({ kind: "tab", tab: "build" });
  });
});
