// @vitest-environment node
import { describe, expect, it } from "vitest";
import type { EnvironmentBinding, PathStep } from "../api/types";
import {
  OWN_PROFILE,
  bindingsForDeploy,
  cleanHost,
  hostOf,
  isHost,
  ownProfile,
  ownStep,
  rowsOf,
  valuesOf,
  withHost,
  withValues,
} from "./own-environment";

const bound: EnvironmentBinding[] = [
  { profile: "dev", environment_id: "e-dev", values: { host: "dev.shop.org", replicas: 2 } },
];

describe("own-environment", () => {
  it("binds an unbound environment to the server's default profile, a bound one keeps its own", () => {
    expect(ownProfile([], "e-prod")).toBe(OWN_PROFILE);
    expect(ownProfile([], "e-prod", "web")).toBe("web");
    expect(ownProfile(bound, "e-dev", "web")).toBe("dev");
  });

  it("reads and sets the address, keeping the other values", () => {
    expect(hostOf(bound, "e-dev")).toBe("dev.shop.org");
    expect(hostOf(bound, "e-prod")).toBe("");
    expect(withHost(bound, "e-dev", "https://new.shop.org/x")).toEqual([
      { profile: "dev", environment_id: "e-dev", values: { replicas: 2, host: "new.shop.org" } },
    ]);
    expect(withHost(bound, "e-prod", "shop.org")).toEqual([
      ...bound,
      { profile: "prod", environment_id: "e-prod", values: { host: "shop.org" } },
    ]);
    expect(withHost(bound, "e-dev", "")[0].values).toEqual({ replicas: 2 });
  });

  it("says what an address is", () => {
    expect(cleanHost(" HTTPS://Shop.Example.org/path?q ")).toBe("shop.example.org");
    expect(isHost("shop.example.org")).toBe(true);
    expect(isHost("localhost")).toBe(true);
    expect(isHost("")).toBe(false);
    expect(isHost("shop example")).toBe(false);
    expect(isHost("-bad.org")).toBe(false);
  });

  it("binds before a deploy only where nothing is bound", () => {
    expect(bindingsForDeploy(bound, "e-dev")).toBeNull();
    expect(bindingsForDeploy(bound, "e-prod")).toEqual([...bound, { profile: "prod", environment_id: "e-prod" }]);
  });

  it("edits a repository chart's values as rows", () => {
    const rows = rowsOf({ host: "a.org", replicas: 2, tls: { on: true } });
    expect(rows).toEqual([
      { key: "host", value: "a.org" },
      { key: "replicas", value: "2" },
      { key: "tls", value: '{"on":true}' },
    ]);
    expect(valuesOf([...rows, { key: " ", value: "dropped" }])).toEqual({
      values: { host: "a.org", replicas: 2, tls: { on: true } },
      duplicate: null,
    });
    expect(valuesOf([{ key: "a", value: "1" }, { key: "a", value: "2" }]).duplicate).toBe("a");
    expect(withValues([], "e-x", { host: "x.org" })).toEqual([
      { profile: "prod", environment_id: "e-x", values: { host: "x.org" } },
    ]);
  });

  it("drops the profile check of the environment step for an own build only", () => {
    const step: PathStep = {
      id: "environment",
      state: "blocked",
      reason: "1 thing is missing before a deploy to dev.",
      checklist: [{ code: "PROFILE_BOUND", text: "A profile of the product is bound to dev.", done: false }],
      action: { kind: "bind_profile", label: "Bind a profile" },
    };
    expect(ownStep(step, false)).toBe(step);
    expect(ownStep(step, true)).toBeUndefined();
    const withSecret: PathStep = {
      ...step,
      checklist: [...step.checklist, { code: "SECRET", text: "SMTP_PASSWORD", done: false }],
    };
    expect(ownStep(withSecret, true)).toMatchObject({ checklist: [{ code: "SECRET" }], action: null });
  });
});
