import { describe, expect, it } from "vitest";
import { fromLayoutFile, toLayoutFile } from "./per-key-editor";

describe("per-key layout file", () => {
  it("round-trips colours by key name", () => {
    const names = ["Esc", "F1", "F2"];
    const file = toLayoutFile("keys", names, ["#ff0000", "#00ff00", "#0000ff"]);
    const back = fromLayoutFile(JSON.parse(JSON.stringify(file)), names, ["#000000", "#000000", "#000000"]);
    expect(back).toEqual({ colors: ["#ff0000", "#00ff00", "#0000ff"], matched: 3 });
  });

  it("keeps base colours for keys missing from the file and matches repeated names in order", () => {
    const file = toLayoutFile("keys", ["Fn", "Fn"], ["#111111", "#222222"]);
    const back = fromLayoutFile(file, ["Fn", "Esc", "Fn"], ["#aaaaaa", "#bbbbbb", "#cccccc"]);
    expect(back).toEqual({ colors: ["#111111", "#bbbbbb", "#222222"], matched: 2 });
  });

  it("rejects other JSON and skips invalid colours", () => {
    expect(fromLayoutFile({ foo: 1 }, ["Esc"], ["#000000"])).toBeNull();
    const bad = { format: "zerorgb-perkey", version: 1, zone: "k", keys: [{ name: "Esc", color: "red" }] };
    expect(fromLayoutFile(bad, ["Esc"], ["#000000"])).toEqual({ colors: ["#000000"], matched: 0 });
  });
});
