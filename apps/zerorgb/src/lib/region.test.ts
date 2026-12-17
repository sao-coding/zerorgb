import { describe, expect, it } from "vitest";
import { toMonitorRect } from "./region";

describe("toMonitorRect", () => {
  it("scales CSS pixels to physical pixels", () => {
    // 150% scaling: a 2293x960 CSS window over a 3440x1440 monitor.
    const r = toMonitorRect({ x: 100, y: 50 }, { x: 300, y: 250 }, { width: 2293.33, height: 960 }, { width: 3440, height: 1440 });
    expect(r).toEqual([150, 75, 300, 300]);
  });

  it("accepts a drag in any direction and clamps to the monitor", () => {
    const r = toMonitorRect({ x: 1100, y: 700 }, { x: -20, y: -5 }, { width: 1000, height: 600 }, { width: 1000, height: 600 });
    expect(r).toEqual([0, 0, 1000, 600]);
  });
});
