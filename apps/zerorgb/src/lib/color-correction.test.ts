import { describe, expect, it } from "vitest";
import { DEFAULT_CORRECTION, DEFAULT_TEMP_K, isIdentityCorrection, tempFactor } from "./color-correction";

describe("tempFactor", () => {
  it("is neutral at 6500 K", () => {
    for (const c of tempFactor(DEFAULT_TEMP_K)) expect(c).toBeCloseTo(1, 6);
  });

  it("attenuates blue for warm temperatures", () => {
    const [r, , b] = tempFactor(3000);
    expect(r).toBeCloseTo(1, 6);
    expect(b).toBeLessThan(0.7);
  });
});

describe("isIdentityCorrection", () => {
  it("detects the default correction", () => {
    expect(isIdentityCorrection(DEFAULT_CORRECTION)).toBe(true);
    expect(isIdentityCorrection({ ...DEFAULT_CORRECTION, gain_b: 50 })).toBe(false);
  });
});
