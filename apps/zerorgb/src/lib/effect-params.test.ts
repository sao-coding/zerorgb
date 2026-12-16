import { describe, expect, it } from "vitest";
import { defaultValues, groupParams, isModified, isVisible, localized } from "./effect-params";
import type { ParamSpec } from "@/types/api";

const spec = (over: Partial<ParamSpec> & { key: string }): ParamSpec => ({
  kind: "slider",
  label: { en: over.key },
  default: 1,
  ...over,
});

describe("effect params", () => {
  it("falls back from locale to base language to English", () => {
    const t = { en: "Speed", "zh-TW": "速度" };
    expect(localized(t, "zh-TW")).toBe("速度");
    expect(localized(t, "en-US")).toBe("Speed");
    expect(localized(t, "ja")).toBe("Speed");
    expect(localized(undefined, "ja", "x")).toBe("x");
  });

  it("hides a parameter until its dependency is met", () => {
    const specs = [
      spec({ key: "mode", kind: "select", default: 0 }),
      spec({
        key: "color",
        kind: "color",
        default: "#fff",
        depends_on: { key: "mode", equals: 1 },
      }),
    ];
    expect(isVisible(specs[1], specs, {})).toBe(false);
    expect(isVisible(specs[1], specs, { mode: 1 })).toBe(true);
  });

  it("groups adjacent visible parameters", () => {
    const specs = [
      spec({ key: "a", group: { en: "One" } }),
      spec({ key: "b", group: { en: "One" } }),
      spec({ key: "c", group: { en: "Two" } }),
      spec({
        key: "d",
        group: { en: "Two" },
        depends_on: { key: "a", equals: 5 },
      }),
    ];
    const g = groupParams(specs, {}, "en");
    expect(g.map((x) => [x.title, x.specs.map((s) => s.key)])).toEqual([
      ["One", ["a", "b"]],
      ["Two", ["c"]],
    ]);
  });

  it("detects modified values and restores defaults", () => {
    const specs = [spec({ key: "a", default: 5 }), spec({ key: "b", kind: "toggle", default: false })];
    expect(isModified(specs, {})).toBe(false);
    expect(isModified(specs, { a: 6 })).toBe(true);
    expect(isModified(specs, defaultValues(specs))).toBe(false);
  });
});
