import { describe, expect, it } from "vitest";
import {
  alignLayerToScreen,
  clampLayerToScreen,
  computeMoveSnap,
  computeResizeSnap,
  findNonOverlappingPosition,
  isRectInsideCircle,
  rotatedBounds,
  snapRotation,
} from "./canvas-geometry";

describe("canvas-geometry", () => {
  it("clamps unrotated layers strictly inside screen bounds", () => {
    expect(clampLayerToScreen({ x: -25, y: 290, w: 100, h: 80 }, 320, 320)).toEqual({
      x: 0,
      y: 240,
      w: 100,
      h: 80,
    });
    expect(clampLayerToScreen({ x: 50, y: 50, w: 500, h: 400 }, 320, 320)).toEqual({
      x: 0,
      y: 0,
      w: 320,
      h: 320,
    });
  });

  it("clamps rotated layers by their bounding box", () => {
    // 100x40 rotated 45 deg has AABB ~99x99.
    const res = clampLayerToScreen({ x: -20, y: -20, w: 100, h: 40, rotation: 45 }, 320, 320);
    const b = rotatedBounds({ ...res, rotation: 45 });
    expect(b.minX).toBeGreaterThanOrEqual(0);
    expect(b.minY).toBeGreaterThanOrEqual(0);
    expect(b.maxX).toBeLessThanOrEqual(320);
    expect(b.maxY).toBeLessThanOrEqual(320);
  });

  it("snaps to screen center and other layers, and disables snap with Alt", () => {
    const others = [{ x: 20, y: 20, w: 60, h: 60 }];
    // Moving near screen center (160)
    const snapped = computeMoveSnap({ x: 112, y: 125, w: 100, h: 80 }, others, 320, 320, 6, false);
    expect(snapped.x).toBe(110); // center 160 -> 160 - 50 = 110
    expect(snapped.xGuides).toContain(160);

    // Alt disables snapping
    const free = computeMoveSnap({ x: 112, y: 125, w: 100, h: 80 }, others, 320, 320, 6, true);
    expect(free.x).toBe(112);
    expect(free.xGuides).toEqual([]);
  });

  it("detects and snaps to equal spacing between two layers", () => {
    const others = [
      { x: 20, y: 100, w: 50, h: 50 }, // maxX = 70
      { x: 230, y: 100, w: 50, h: 50 }, // minX = 230; gap = 160
    ];
    // Moving a 60px wide layer near middle: equal gap = (160 - 60)/2 = 50 -> x = 120
    const res = computeMoveSnap({ x: 123, y: 100, w: 60, h: 50 }, others, 320, 320, 6, false);
    expect(res.x).toBe(120);
    expect(res.spacingGuides.length).toBeGreaterThan(0);
    expect(res.spacingGuides[0]?.segments.map((s) => s.gap)).toEqual([50, 50]);
  });

  it("snaps resizing edges and clamps to screen bounds", () => {
    const others = [{ x: 200, y: 40, w: 80, h: 80 }];
    const res = computeResizeSnap({ x: 40, y: 40, w: 100, h: 80 }, "e", 57, 0, others, 320, 320, 6, {
      keepAspect: false,
      disableSnap: false,
    });
    expect(res.x + res.w).toBe(200);
    expect(res.xGuides).toContain(200);

    // Resizing past screen right clamps to 320
    const clamped = computeResizeSnap({ x: 200, y: 40, w: 100, h: 80 }, "e", 90, 0, [], 320, 320, 6, {
      keepAspect: false,
      disableSnap: true,
    });
    expect(clamped.x + clamped.w).toBe(320);
  });

  it("snaps rotation to 15 degrees with Shift and aligns rotated boxes", () => {
    expect(snapRotation(22, true)).toBe(15);
    expect(snapRotation(38, true)).toBe(45);
    expect(snapRotation(-21, true)).toBe(-15);

    const aligned = alignLayerToScreen({ x: 50, y: 50, w: 100, h: 40, rotation: 45 }, "left", 320, 320);
    const b = rotatedBounds({ ...aligned, rotation: 45 });
    expect(b.minX).toBeGreaterThanOrEqual(0);
    expect(b.minX).toBeLessThan(1.5);
  });

  it("places new widgets in free space without full overlap and stays inside screen bounds", () => {
    // Empty screen centers widget
    expect(findNonOverlappingPosition(100, 80, [], 400, 400)).toEqual({
      x: 150,
      y: 160,
      w: 100,
      h: 80,
    });

    // Existing widgets occupy top half and center -> new widget picks open lower half
    const existing = [
      { x: 60, y: 40, w: 120, h: 120 },
      { x: 210, y: 40, w: 130, h: 120 },
      { x: 140, y: 150, w: 120, h: 80 },
    ];
    const placed = findNonOverlappingPosition(110, 90, existing, 400, 400);
    expect(placed.x).toBeGreaterThanOrEqual(0);
    expect(placed.y).toBeGreaterThanOrEqual(0);
    expect(placed.x + placed.w).toBeLessThanOrEqual(400);
    expect(placed.y + placed.h).toBeLessThanOrEqual(400);
    for (const o of existing) {
      const ix = Math.max(0, Math.min(placed.x + placed.w, o.x + o.w) - Math.max(placed.x, o.x));
      const iy = Math.max(0, Math.min(placed.y + placed.h, o.y + o.h) - Math.max(placed.y, o.y));
      expect(ix * iy).toBe(0);
    }

    // Round 400x400 screen with 3 existing widgets: clamps inside visible circle & scales down to zero-overlap free spot
    const draggedCorner = clampLayerToScreen({ x: 0, y: 0, w: 100, h: 100 }, 400, 400, 12, true);
    expect(isRectInsideCircle(draggedCorner.x, draggedCorner.y, draggedCorner.w, draggedCorner.h, 400, 400)).toBe(true);

    const roundExisting = [
      { x: 40, y: 25, w: 150, h: 150 },
      { x: 210, y: 25, w: 150, h: 150 },
      { x: 80, y: 230, w: 240, h: 90 },
    ];
    const roundPlaced = findNonOverlappingPosition(160, 160, roundExisting, 400, 400, { round: true });
    expect(isRectInsideCircle(roundPlaced.x, roundPlaced.y, roundPlaced.w, roundPlaced.h, 400, 400)).toBe(true);
    for (const o of roundExisting) {
      const ix = Math.max(0, Math.min(roundPlaced.x + roundPlaced.w, o.x + o.w) - Math.max(roundPlaced.x, o.x));
      const iy = Math.max(0, Math.min(roundPlaced.y + roundPlaced.h, o.y + o.h) - Math.max(roundPlaced.y, o.y));
      expect(ix * iy).toBe(0);
    }
  });

  it("computes edge margins and snaps equal opposite or same-side margins on move and resize", () => {
    // Move near center -> left margin == right margin (snapped)
    const centered = computeMoveSnap({ x: 108, y: 40, w: 100, h: 60 }, [], 320, 320, 6, false);
    expect(centered.x).toBe(110);
    const leftM = centered.edgeMargins.find((m) => m.side === "left");
    const rightM = centered.edgeMargins.find((m) => m.side === "right");
    const topM = centered.edgeMargins.find((m) => m.side === "top");
    const bottomM = centered.edgeMargins.find((m) => m.side === "bottom");
    expect(leftM?.margin).toBe(110);
    expect(rightM?.margin).toBe(110);
    expect(leftM?.snapped).toBe(true);
    expect(rightM?.snapped).toBe(true);
    expect(topM?.margin).toBe(40);
    expect(topM?.snapped).toBe(false);
    expect(bottomM?.margin).toBe(220);

    // Move near another widget's same-side margin (left = 36)
    const others = [{ x: 36, y: 20, w: 80, h: 40 }];
    const matchedLeft = computeMoveSnap({ x: 39, y: 120, w: 100, h: 60 }, others, 320, 320, 6, false);
    expect(matchedLeft.x).toBe(36);
    const matchedGuide = matchedLeft.edgeMargins.find((m) => m.side === "left");
    expect(matchedGuide?.snapped).toBe(true);
    expect(matchedGuide?.margin).toBe(36);
    expect(matchedGuide?.matchedSegments.map((s) => s.margin)).toEqual([36]);

    // Resize east edge until right margin == left margin (50px)
    const resizedEq = computeResizeSnap({ x: 50, y: 80, w: 120, h: 60 }, "e", 98, 0, [], 320, 320, 6, {
      keepAspect: false,
      disableSnap: false,
    });
    expect(resizedEq.w).toBe(220); // 320 - 50 - 50
    expect(resizedEq.edgeMargins.find((m) => m.side === "left")?.snapped).toBe(true);
    expect(resizedEq.edgeMargins.find((m) => m.side === "right")?.margin).toBe(50);
    expect(resizedEq.edgeMargins.find((m) => m.side === "right")?.snapped).toBe(true);

    // Resize south edge to match another widget's bottom margin (25px)
    const otherBottom = [{ x: 200, y: 200, w: 60, h: 95 }]; // bottom margin = 320 - 295 = 25
    const resizedMatch = computeResizeSnap({ x: 40, y: 40, w: 100, h: 120 }, "s", 0, 132, otherBottom, 320, 320, 6, {
      keepAspect: false,
      disableSnap: false,
    });
    expect(resizedMatch.y + resizedMatch.h).toBe(295);
    const bottomGuide = resizedMatch.edgeMargins.find((m) => m.side === "bottom");
    expect(bottomGuide?.snapped).toBe(true);
    expect(bottomGuide?.margin).toBe(25);
    expect(bottomGuide?.matchedSegments.map((s) => s.margin)).toEqual([25]);
  });

  it("supports equalMargins alignment and round-screen circle margin bounds", () => {
    const eq = alignLayerToScreen({ x: 20, y: 30, w: 160, h: 80 }, "equalMargins", 480, 480, true);
    expect(eq).toEqual({ x: 160, y: 200, w: 160, h: 80 });
    expect(isRectInsideCircle(eq.x, eq.y, eq.w, eq.h, 480, 480)).toBe(true);

    // On round 480x480 screen, another widget at y=80 has a left circle margin; moving widget at y=280 snaps to same circle margin
    const topWidget = { x: 80, y: 80, w: 120, h: 60 }; // circleMinX at y=80 (dy=160) = 240 - sqrt(240^2 - 160^2) ≈ 61.1 -> margin ≈ 18.9
    const movedRound = computeMoveSnap({ x: 40, y: 280, w: 120, h: 60 }, [topWidget], 480, 480, 8, false, true);
    expect(isRectInsideCircle(movedRound.x, movedRound.y, 120, 60, 480, 480)).toBe(true);
    const lm = movedRound.edgeMargins.find((m) => m.side === "left");
    expect(lm?.snapped).toBe(true);
    expect(lm?.matchedSegments.length).toBe(1);
  });
});
