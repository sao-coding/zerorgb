import { describe, expect, it } from "vitest";
import { presetRect, toMonitorRect } from "./region";

describe("toMonitorRect", () => {
  it("scales CSS pixels to physical pixels", () => {
    // 150% scaling: a 2293x960 CSS window over a 3440x1440 monitor.
    const r = toMonitorRect(
      { x: 100, y: 50 },
      { x: 300, y: 250 },
      { width: 2293.33, height: 960 },
      { width: 3440, height: 1440 },
    );
    expect(r).toEqual([150, 75, 300, 300]);
  });

  it("accepts a drag in any direction and clamps to the monitor", () => {
    const r = toMonitorRect(
      { x: 1100, y: 700 },
      { x: -20, y: -5 },
      { width: 1000, height: 600 },
      { width: 1000, height: 600 },
    );
    expect(r).toEqual([0, 0, 1000, 600]);
  });
});

describe("presetRect", () => {
  it("matches the known monitor areas", () => {
    expect(presetRect("21:9", 1920, 1080)).toEqual([0, 135, 1920, 810]);
    expect(presetRect("16:9", 1920, 1080)).toEqual([0, 0, 1920, 1080]);
    expect(presetRect("4:3", 1920, 1080)).toEqual([240, 0, 1440, 1080]);
    expect(presetRect("16:9-21:9", 1920, 1080)).toEqual(presetRect("21:9", 1920, 1080));
    expect(presetRect("21:9", 2560, 1440)).toEqual([0, 180, 2560, 1080]);
    expect(presetRect("2.39:1", 2560, 1440)).toEqual([0, 184, 2560, 1072]);
    expect(presetRect("16:9", 3440, 1440)).toEqual([440, 0, 2560, 1440]);
    expect(presetRect("16:9-21:9", 3440, 1440)).toEqual([440, 180, 2560, 1080]);
    expect(presetRect("4:3", 3440, 1440)).toEqual([760, 0, 1920, 1440]);
    expect(presetRect("21:9", 3440, 1440)).toEqual([13, 0, 3414, 1440]);
  });

  it("leaves full and custom to the stored rectangle", () => {
    expect(presetRect("full", 1920, 1080)).toBeNull();
    expect(presetRect("custom", 1920, 1080)).toBeNull();
  });
});
