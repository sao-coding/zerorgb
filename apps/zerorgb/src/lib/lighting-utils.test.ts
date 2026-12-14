import { describe, expect, it } from "vitest";
import { hexToHsv, hsvToHex } from "./lighting-utils";

describe("hexToHsv", () => {
  it("parses primary colors", () => {
    expect(hexToHsv("#ff0000")).toEqual({ h: 0, s: 100, v: 100 });
    expect(hexToHsv("#00ff00")).toEqual({ h: 120, s: 100, v: 100 });
    expect(hexToHsv("0000ff")).toEqual({ h: 240, s: 100, v: 100 });
  });

  it("falls back on invalid input", () => {
    expect(hexToHsv("nope")).toEqual({ h: 0, s: 100, v: 100 });
  });
});

describe("hsvToHex", () => {
  it("round-trips through hexToHsv", () => {
    for (const hex of ["#ff0000", "#00ff00", "#0000ff", "#ffffff", "#000000", "#ff8800"]) {
      const { h, s, v } = hexToHsv(hex);
      expect(hsvToHex(h, s, v)).toBe(hex);
    }
  });

  it("wraps hue and clamps saturation/value", () => {
    expect(hsvToHex(360, 100, 100)).toBe("#ff0000");
    expect(hsvToHex(-120, 150, 150)).toBe("#0000ff");
  });
});
