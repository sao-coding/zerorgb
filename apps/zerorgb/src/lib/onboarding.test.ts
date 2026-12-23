import { describe, expect, it } from "vitest";
import type { StoreEntry, StoreIndexView } from "@/types/api";
import { initialStep, installTargets, mergePlan, neighbourStep, shouldAutoShow, unclaimedDevices } from "./onboarding";

const entry = (id: string, over: Partial<StoreEntry> = {}) =>
  ({
    id,
    installed_version: null,
    broken: false,
    compat: { state: "ok" },
    matched_devices: [{ name: `${id} board`, vid: 1, pid: 2 }],
    ...over,
  }) as StoreEntry;

const view = (entries: StoreEntry[], recommended: StoreEntry[]) =>
  ({ entries, recommendations: recommended.map((e) => ({ entry: e })) }) as StoreIndexView;

describe("trigger", () => {
  const state = { completed: false, step: "plugins" as const, minimized: false };

  it("opens only while unfinished and not minimized", () => {
    expect(shouldAutoShow(state)).toBe(true);
    expect(shouldAutoShow({ ...state, completed: true })).toBe(false);
    expect(shouldAutoShow({ ...state, minimized: true })).toBe(false);
  });

  it("resumes an unfinished run and restarts a finished one", () => {
    expect(initialStep(state)).toBe("plugins");
    expect(initialStep({ completed: true, step: "finish" })).toBe("detect");
  });
});

describe("steps", () => {
  it("moves one step and stops at the ends", () => {
    expect(neighbourStep("detect", 1)).toBe("plugins");
    expect(neighbourStep("plugins", -1)).toBe("detect");
    expect(neighbourStep("detect", -1)).toBe("detect");
    expect(neighbourStep("finish", 1)).toBe("finish");
  });

  it("keeps installed plugins listed and drops ones gone from the index", () => {
    const done = entry("a", { installed_version: "1.0.0" });
    const next = entry("b");
    expect(mergePlan(["a", "gone"], view([done, next], [next]))).toEqual(["a", "b"]);
  });

  it("installs checked, compatible, not yet working plugins, including failed ones again", () => {
    const entries = [
      entry("ok"),
      entry("off"),
      entry("done", { installed_version: "1" }),
      entry("broken", { installed_version: "1", broken: true }),
      entry("old", { compat: { state: "app_too_old", min_app_version: "9" } }),
    ];
    expect(installTargets(entries, new Set(["off"])).map((e) => e.id)).toEqual(["ok", "broken"]);
  });

  it("names unclaimed devices once, skipping working plugins", () => {
    const same = [{ name: "Strip", vid: 1, pid: 2 }];
    const found = unclaimedDevices(
      view(
        [
          entry("a", { matched_devices: same }),
          entry("b", { matched_devices: same }),
          entry("c", { installed_version: "1" }),
        ],
        [],
      ),
    );
    expect(found.map((d) => d.name)).toEqual(["Strip"]);
    expect(unclaimedDevices(null)).toEqual([]);
  });
});
