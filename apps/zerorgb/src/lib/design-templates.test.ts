import { describe, expect, it } from "vitest";
import { instantiateTemplate, presetTemplates, templateFits } from "@/lib/design-templates";
import { toDisplayDraft, toDisplayState } from "@/lib/display-utils";

describe("templateFits", () => {
  it("matches exact sizes and aspects", () => {
    expect(templateFits([{ width: 1920, height: 480 }], 1920, 480, false)).toBe(true);
    expect(templateFits([{ width: 1920, height: 480 }], 320, 320, false)).toBe(false);
    expect(templateFits([{ aspect: "round" }], 400, 400, true)).toBe(true);
    expect(templateFits([{ aspect: "square" }], 400, 400, true)).toBe(false);
    expect(templateFits([{ aspect: "wide" }], 1920, 480, false)).toBe(true);
    expect(templateFits([], 123, 45, false)).toBe(true);
  });

  it("every preset targets a known screen shape", () => {
    const shapes = [
      (tpl: { targets: Parameters<typeof templateFits>[0] }) => templateFits(tpl.targets, 1920, 480, false),
      (tpl: { targets: Parameters<typeof templateFits>[0] }) => templateFits(tpl.targets, 320, 320, false),
      (tpl: { targets: Parameters<typeof templateFits>[0] }) => templateFits(tpl.targets, 400, 400, true),
    ];
    const unmatched = presetTemplates().filter((tpl) => !shapes.some((fits) => fits(tpl)));
    expect(unmatched).toEqual([]);
  });
});

describe("instantiateTemplate", () => {
  it("scales normalized layers to the screen", () => {
    const tpl = presetTemplates()[0];
    const { layers } = instantiateTemplate(tpl, 1000, 500);
    expect(layers).toHaveLength(tpl.layers.length);
    expect(layers[0].x).toBe(Math.round(tpl.layers[0].x * 1000));
    expect(new Set(layers.map((l) => l.id)).size).toBe(layers.length);
  });
});

describe("design draft", () => {
  it("round trips background image and layers", () => {
    const state = {
      mode: { mode: "canvas" as const, background_color: "#112233", background: "C:/a.gif", layers: [] },
      brightness: 50,
      rotation: 90,
    };
    const draft = toDisplayDraft(state);
    expect(draft.kind).toBe("canvas");
    expect(draft.canvasBackground).toBe("C:/a.gif");
    expect(toDisplayState(draft)).toEqual(state);
  });
});
