export const MIN_LAYER_SIZE = 12;

export type ResizeHandle = "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w";
export type ScreenAlign = "left" | "center" | "right" | "top" | "middle" | "bottom" | "equalMargins";
export type EdgeSide = "left" | "right" | "top" | "bottom";

export interface EdgeBounds {
  minX: number;
  maxX: number;
  minY: number;
  maxY: number;
}

export interface MatchedMarginSegment {
  from: number;
  to: number;
  cross: number;
  margin: number;
}

export interface EdgeMarginGuide {
  side: EdgeSide;
  from: number;
  to: number;
  cross: number;
  margin: number;
  snapped: boolean;
  matchedSegments: MatchedMarginSegment[];
}

export interface LayerRect {
  id?: string;
  x: number;
  y: number;
  w: number;
  h: number;
  rotation?: number;
}

export interface RotatedBounds {
  minX: number;
  maxX: number;
  minY: number;
  maxY: number;
  aabbW: number;
  aabbH: number;
  ex: number;
  ey: number;
  cx: number;
  cy: number;
}

export interface SpacingSegment {
  from: number;
  to: number;
  cross: number;
  gap: number;
}

export interface SpacingGuide {
  axis: "x" | "y";
  segments: SpacingSegment[];
}

export interface SnapResult {
  x: number;
  y: number;
  xGuides: number[];
  yGuides: number[];
  spacingGuides: SpacingGuide[];
  edgeMargins: EdgeMarginGuide[];
}

export interface ResizeSnapResult {
  x: number;
  y: number;
  w: number;
  h: number;
  xGuides: number[];
  yGuides: number[];
  edgeMargins: EdgeMarginGuide[];
}

function clampNum(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, v));
}

export function rotatedBounds(rect: LayerRect): RotatedBounds {
  const rot = rect.rotation ?? 0;
  const rad = (rot * Math.PI) / 180;
  const cos = Math.abs(Math.cos(rad));
  const sin = Math.abs(Math.sin(rad));
  const hw = rect.w / 2;
  const hh = rect.h / 2;
  const ex = hw * cos + hh * sin;
  const ey = hw * sin + hh * cos;
  const cx = rect.x + hw;
  const cy = rect.y + hh;
  return {
    minX: cx - ex,
    maxX: cx + ex,
    minY: cy - ey,
    maxY: cy + ey,
    aabbW: ex * 2,
    aabbH: ey * 2,
    ex,
    ey,
    cx,
    cy,
  };
}

export function isRectInsideCircle(
  x: number,
  y: number,
  w: number,
  h: number,
  screenW: number,
  screenH: number,
  rotation = 0,
): boolean {
  const rx = screenW / 2;
  const ry = screenH / 2;
  if (rx <= 0 || ry <= 0) return false;
  const cx = rx;
  const cy = ry;
  const bcx = x + w / 2;
  const bcy = y + h / 2;
  const corners =
    Math.abs(rotation) < 1e-4
      ? [
          [x, y],
          [x + w, y],
          [x, y + h],
          [x + w, y + h],
        ]
      : (() => {
          const rad = (rotation * Math.PI) / 180;
          const c = Math.cos(rad);
          const s = Math.sin(rad);
          const hw = w / 2;
          const hh = h / 2;
          return [
            [-hw, -hh],
            [hw, -hh],
            [-hw, hh],
            [hw, hh],
          ].map(([lx, ly]) => [bcx + lx * c - ly * s, bcy + lx * s + ly * c]);
        })();
  return corners.every(([px, py]) => ((px - cx) / rx) ** 2 + ((py - cy) / ry) ** 2 <= 1.001);
}

/**
 * Clamps a layer's size and position so that its rotated axis-aligned bounding box
 * stays completely inside `[0, screenW] x [0, screenH]` (and the visible ellipse when `round` is true).
 */
export function clampLayerToScreen(
  rect: LayerRect,
  screenW: number,
  screenH: number,
  minSize = MIN_LAYER_SIZE,
  round = false,
): { x: number; y: number; w: number; h: number } {
  const safeMinW = Math.min(minSize, Math.max(1, screenW));
  const safeMinH = Math.min(minSize, Math.max(1, screenH));
  let w = clampNum(Math.round(rect.w), safeMinW, Math.max(safeMinW, screenW));
  let h = clampNum(Math.round(rect.h), safeMinH, Math.max(safeMinH, screenH));
  const rot = rect.rotation ?? 0;
  const normalizedRot = ((rot % 180) + 180) % 180;
  const axisAligned = normalizedRot < 1e-4 || Math.abs(normalizedRot - 180) < 1e-4;

  let x: number;
  let y: number;
  if (axisAligned) {
    x = clampNum(Math.round(rect.x), 0, Math.max(0, screenW - w));
    y = clampNum(Math.round(rect.y), 0, Math.max(0, screenH - h));
  } else {
    let b = rotatedBounds({ x: rect.x, y: rect.y, w, h, rotation: rot });
    if (b.aabbW > screenW || b.aabbH > screenH) {
      const fit = Math.min(screenW / Math.max(1, b.aabbW), screenH / Math.max(1, b.aabbH));
      w = Math.max(safeMinW, Math.floor(w * fit));
      h = Math.max(safeMinH, Math.floor(h * fit));
      b = rotatedBounds({ x: rect.x, y: rect.y, w, h, rotation: rot });
    }

    const minAllowedX = Math.ceil(b.ex - w / 2);
    const maxAllowedX = Math.floor(screenW - b.ex - w / 2);
    const minAllowedY = Math.ceil(b.ey - h / 2);
    const maxAllowedY = Math.floor(screenH - b.ey - h / 2);

    x =
      minAllowedX <= maxAllowedX
        ? clampNum(Math.round(rect.x), minAllowedX, maxAllowedX)
        : Math.round((screenW - w) / 2);
    y =
      minAllowedY <= maxAllowedY
        ? clampNum(Math.round(rect.y), minAllowedY, maxAllowedY)
        : Math.round((screenH - h) / 2);
  }

  if (round && screenW > 0 && screenH > 0) {
    const rx = screenW / 2;
    const ry = screenH / 2;
    const b = rotatedBounds({ x, y, w, h, rotation: rot });
    const inscribedSq = (b.aabbW / (2 * rx)) ** 2 + (b.aabbH / (2 * ry)) ** 2;
    if (inscribedSq <= 1.0) {
      const maxDy = ry * Math.sqrt(Math.max(0, 1 - (b.aabbW / (2 * rx)) ** 2));
      const allowedHalfY = Math.max(0, maxDy - b.aabbH / 2);
      const targetCy = clampNum(b.cy, ry - allowedHalfY, ry + allowedHalfY);
      const worstDy = Math.max(Math.abs(targetCy - b.aabbH / 2 - ry), Math.abs(targetCy + b.aabbH / 2 - ry));
      const maxDx = rx * Math.sqrt(Math.max(0, 1 - Math.min(1, (worstDy / ry) ** 2)));
      const allowedHalfX = Math.max(0, maxDx - b.aabbW / 2);
      const targetCx = clampNum(b.cx, rx - allowedHalfX, rx + allowedHalfX);
      x = Math.round(targetCx - w / 2);
      y = Math.round(targetCy - h / 2);
      // Guard integer rounding edge by nudging 1px toward center if needed
      for (let i = 0; i < 4 && !isRectInsideCircle(x, y, w, h, screenW, screenH, rot); i++) {
        const curCx = x + w / 2;
        const curCy = y + h / 2;
        if (Math.abs(curCx - rx) > 0.5) x += curCx > rx ? -1 : 1;
        if (Math.abs(curCy - ry) > 0.5) y += curCy > ry ? -1 : 1;
      }
      x = clampNum(x, 0, Math.max(0, screenW - w));
      y = clampNum(y, 0, Math.max(0, screenH - h));
    }
  }

  return { x, y, w, h };
}

function collectAxisTargets(others: LayerRect[], axis: "x" | "y", screenSize: number): number[] {
  const targets = [0, screenSize / 2, screenSize];
  for (const o of others) {
    const b = rotatedBounds(o);
    if (axis === "x") {
      targets.push(b.minX, b.cx, b.maxX);
    } else {
      targets.push(b.minY, b.cy, b.maxY);
    }
  }
  return targets;
}

/**
 * Returns the effective screen edge bounds `[minX, maxX] x [minY, maxY]` for a layer box.
 * On rectangular screens this is `[0, screenW] x [0, screenH]`; on round screens it uses the
 * inscribed circle chord at the box's orthogonal span.
 */
export function edgeBoundsForBox(b: RotatedBounds, screenW: number, screenH: number, round: boolean): EdgeBounds {
  if (!round || screenW <= 0 || screenH <= 0) {
    return { minX: 0, maxX: screenW, minY: 0, maxY: screenH };
  }
  const rx = screenW / 2;
  const ry = screenH / 2;
  const worstDy = Math.min(ry, Math.max(Math.abs(b.minY - ry), Math.abs(b.maxY - ry)));
  const maxDx = rx * Math.sqrt(Math.max(0, 1 - (worstDy / ry) ** 2));
  const worstDx = Math.min(rx, Math.max(Math.abs(b.minX - rx), Math.abs(b.maxX - rx)));
  const maxDy = ry * Math.sqrt(Math.max(0, 1 - (worstDx / rx) ** 2));
  return {
    minX: rx - maxDx,
    maxX: rx + maxDx,
    minY: ry - maxDy,
    maxY: ry + maxDy,
  };
}

function measureOtherMargins(others: LayerRect[], screenW: number, screenH: number, round: boolean) {
  return others.map((o) => {
    const ob = rotatedBounds(o);
    const oBounds = edgeBoundsForBox(ob, screenW, screenH, round);
    return {
      ob,
      oBounds,
      left: Math.max(0, ob.minX - oBounds.minX),
      right: Math.max(0, oBounds.maxX - ob.maxX),
      top: Math.max(0, ob.minY - oBounds.minY),
      bottom: Math.max(0, oBounds.maxY - ob.maxY),
    };
  });
}

export function computeEdgeMarginGuides(
  rect: LayerRect,
  others: LayerRect[],
  screenW: number,
  screenH: number,
  round: boolean,
  disableSnap: boolean,
): EdgeMarginGuide[] {
  const fb = rotatedBounds(rect);
  const fBounds = edgeBoundsForBox(fb, screenW, screenH, round);
  const leftRaw = Math.max(0, fb.minX - fBounds.minX);
  const rightRaw = Math.max(0, fBounds.maxX - fb.maxX);
  const topRaw = Math.max(0, fb.minY - fBounds.minY);
  const bottomRaw = Math.max(0, fBounds.maxY - fb.maxY);

  const otherMargins = disableSnap ? [] : measureOtherMargins(others, screenW, screenH, round);
  const eqH =
    !disableSnap &&
    (leftRaw >= 0.5 || rightRaw >= 0.5) &&
    (Math.abs(fb.cx - screenW / 2) < 0.75 || Math.abs(leftRaw - rightRaw) < 0.75);
  const eqV =
    !disableSnap &&
    (topRaw >= 0.5 || bottomRaw >= 0.5) &&
    (Math.abs(fb.cy - screenH / 2) < 0.75 || Math.abs(topRaw - bottomRaw) < 0.75);

  const leftMatched: MatchedMarginSegment[] = [];
  const rightMatched: MatchedMarginSegment[] = [];
  const topMatched: MatchedMarginSegment[] = [];
  const bottomMatched: MatchedMarginSegment[] = [];

  for (const o of otherMargins) {
    if (o.left >= 0.5 && Math.abs(leftRaw - o.left) < 0.75) {
      leftMatched.push({ from: o.oBounds.minX, to: o.ob.minX, cross: o.ob.cy, margin: Math.round(o.left) });
    }
    if (o.right >= 0.5 && Math.abs(rightRaw - o.right) < 0.75) {
      rightMatched.push({ from: o.ob.maxX, to: o.oBounds.maxX, cross: o.ob.cy, margin: Math.round(o.right) });
    }
    if (o.top >= 0.5 && Math.abs(topRaw - o.top) < 0.75) {
      topMatched.push({ from: o.oBounds.minY, to: o.ob.minY, cross: o.ob.cx, margin: Math.round(o.top) });
    }
    if (o.bottom >= 0.5 && Math.abs(bottomRaw - o.bottom) < 0.75) {
      bottomMatched.push({ from: o.ob.maxY, to: o.oBounds.maxY, cross: o.ob.cx, margin: Math.round(o.bottom) });
    }
  }

  return [
    {
      side: "left",
      from: fBounds.minX,
      to: fb.minX,
      cross: fb.cy,
      margin: Math.round(leftRaw),
      snapped: eqH || leftMatched.length > 0,
      matchedSegments: leftMatched,
    },
    {
      side: "right",
      from: fb.maxX,
      to: fBounds.maxX,
      cross: fb.cy,
      margin: Math.round(rightRaw),
      snapped: eqH || rightMatched.length > 0,
      matchedSegments: rightMatched,
    },
    {
      side: "top",
      from: fBounds.minY,
      to: fb.minY,
      cross: fb.cx,
      margin: Math.round(topRaw),
      snapped: eqV || topMatched.length > 0,
      matchedSegments: topMatched,
    },
    {
      side: "bottom",
      from: fb.maxY,
      to: fBounds.maxY,
      cross: fb.cx,
      margin: Math.round(bottomRaw),
      snapped: eqV || bottomMatched.length > 0,
      matchedSegments: bottomMatched,
    },
  ];
}

interface EqualSpacingCandidate {
  pos: number;
  dist: number;
  segments: SpacingSegment[];
}

function findEqualSpacingCandidates(
  movingSpan: number,
  movingCrossMin: number,
  movingCrossMax: number,
  rawStart: number,
  others: LayerRect[],
  axis: "x" | "y",
  threshold: number,
): EqualSpacingCandidate[] {
  const boxes = others
    .map((o) => {
      const b = rotatedBounds(o);
      return axis === "x"
        ? { min: b.minX, max: b.maxX, crossMin: b.minY, crossMax: b.maxY, crossMid: b.cy }
        : { min: b.minY, max: b.maxY, crossMin: b.minX, crossMax: b.maxX, crossMid: b.cx };
    })
    .toSorted((a, b) => a.min - b.min);

  const candidates: EqualSpacingCandidate[] = [];
  const movingCrossMid = (movingCrossMin + movingCrossMax) / 2;

  for (let i = 0; i < boxes.length; i++) {
    const a = boxes[i];
    for (let j = i + 1; j < boxes.length; j++) {
      const b = boxes[j];
      const gapAB = b.min - a.max;
      if (gapAB < 1) continue;

      // 1. Moving item centered in gap between A and B: [A] --g-- [M] --g-- [B]
      const betweenSpan = gapAB - movingSpan;
      if (betweenSpan >= 2) {
        const g = betweenSpan / 2;
        const targetStart = a.max + g;
        const dist = Math.abs(rawStart - targetStart);
        if (dist <= threshold) {
          const cross = (a.crossMid + b.crossMid + movingCrossMid) / 3;
          candidates.push({
            pos: Math.round(targetStart),
            dist,
            segments: [
              { from: a.max, to: targetStart, cross, gap: Math.round(g) },
              { from: targetStart + movingSpan, to: b.min, cross, gap: Math.round(g) },
            ],
          });
        }
      }

      // 2. Moving item to the right of B with gapAB: [A] --g-- [B] --g-- [M]
      const rightStart = b.max + gapAB;
      if (Math.abs(rawStart - rightStart) <= threshold) {
        const cross = (a.crossMid + b.crossMid + movingCrossMid) / 3;
        candidates.push({
          pos: Math.round(rightStart),
          dist: Math.abs(rawStart - rightStart),
          segments: [
            { from: a.max, to: b.min, cross, gap: Math.round(gapAB) },
            { from: b.max, to: rightStart, cross, gap: Math.round(gapAB) },
          ],
        });
      }

      // 3. Moving item to the left of A with gapAB: [M] --g-- [A] --g-- [B]
      const leftStart = a.min - gapAB - movingSpan;
      if (Math.abs(rawStart - leftStart) <= threshold) {
        const cross = (a.crossMid + b.crossMid + movingCrossMid) / 3;
        candidates.push({
          pos: Math.round(leftStart),
          dist: Math.abs(rawStart - leftStart),
          segments: [
            { from: leftStart + movingSpan, to: a.min, cross, gap: Math.round(gapAB) },
            { from: a.max, to: b.min, cross, gap: Math.round(gapAB) },
          ],
        });
      }
    }
  }

  return candidates;
}

/**
 * Computes snapped position and guide lines while moving a layer.
 * Holding Alt (`disableSnap`) bypasses snapping while still clamping to screen bounds.
 */
export function computeMoveSnap(
  moving: LayerRect,
  others: LayerRect[],
  screenW: number,
  screenH: number,
  threshold: number,
  disableSnap: boolean,
  round = false,
): SnapResult {
  const clampedRaw = clampLayerToScreen(moving, screenW, screenH, MIN_LAYER_SIZE, round);
  if (disableSnap) {
    return {
      x: clampedRaw.x,
      y: clampedRaw.y,
      xGuides: [],
      yGuides: [],
      spacingGuides: [],
      edgeMargins: computeEdgeMarginGuides(
        { ...moving, x: clampedRaw.x, y: clampedRaw.y },
        others,
        screenW,
        screenH,
        round,
        true,
      ),
    };
  }

  const b = rotatedBounds({ ...moving, x: clampedRaw.x, y: clampedRaw.y });
  const bounds = edgeBoundsForBox(b, screenW, screenH, round);
  const otherMargins = measureOtherMargins(others, screenW, screenH, round);
  const xOffset = b.minX - clampedRaw.x;
  const yOffset = b.minY - clampedRaw.y;

  const xTargets = collectAxisTargets(others, "x", screenW);
  const yTargets = collectAxisTargets(others, "y", screenH);

  const xAnchors = [
    { off: 0, pos: b.minX },
    { off: b.aabbW / 2, pos: b.cx },
    { off: b.aabbW, pos: b.maxX },
  ];
  const yAnchors = [
    { off: 0, pos: b.minY },
    { off: b.aabbH / 2, pos: b.cy },
    { off: b.aabbH, pos: b.maxY },
  ];

  let bestDx: { dist: number; minPos: number; guide: number } | null = null;
  for (const tVal of xTargets) {
    for (const a of xAnchors) {
      const dist = Math.abs(a.pos - tVal);
      if (dist <= threshold && (!bestDx || dist < bestDx.dist)) {
        bestDx = { dist, minPos: Math.round(tVal - a.off), guide: tVal };
      }
    }
  }
  for (const o of otherMargins) {
    const leftTarget = bounds.minX + o.left;
    const distL = Math.abs(b.minX - leftTarget);
    if (distL <= threshold && (!bestDx || distL < bestDx.dist)) {
      bestDx = { dist: distL, minPos: Math.round(leftTarget), guide: leftTarget };
    }
    const rightEdgeTarget = bounds.maxX - o.right;
    const distR = Math.abs(b.maxX - rightEdgeTarget);
    if (distR <= threshold && (!bestDx || distR < bestDx.dist)) {
      bestDx = { dist: distR, minPos: Math.round(rightEdgeTarget - b.aabbW), guide: rightEdgeTarget };
    }
  }

  let bestDy: { dist: number; minPos: number; guide: number } | null = null;
  for (const tVal of yTargets) {
    for (const a of yAnchors) {
      const dist = Math.abs(a.pos - tVal);
      if (dist <= threshold && (!bestDy || dist < bestDy.dist)) {
        bestDy = { dist, minPos: Math.round(tVal - a.off), guide: tVal };
      }
    }
  }
  for (const o of otherMargins) {
    const topTarget = bounds.minY + o.top;
    const distT = Math.abs(b.minY - topTarget);
    if (distT <= threshold && (!bestDy || distT < bestDy.dist)) {
      bestDy = { dist: distT, minPos: Math.round(topTarget), guide: topTarget };
    }
    const bottomEdgeTarget = bounds.maxY - o.bottom;
    const distB = Math.abs(b.maxY - bottomEdgeTarget);
    if (distB <= threshold && (!bestDy || distB < bestDy.dist)) {
      bestDy = { dist: distB, minPos: Math.round(bottomEdgeTarget - b.aabbH), guide: bottomEdgeTarget };
    }
  }

  const spacingX = findEqualSpacingCandidates(b.aabbW, b.minY, b.maxY, b.minX, others, "x", threshold).toSorted(
    (a, c) => a.dist - c.dist,
  )[0];

  const spacingY = findEqualSpacingCandidates(b.aabbH, b.minX, b.maxX, b.minY, others, "y", threshold).toSorted(
    (a, c) => a.dist - c.dist,
  )[0];

  let snappedMinX = b.minX;
  const spacingGuides: SpacingGuide[] = [];
  if (bestDx && (!spacingX || bestDx.dist <= spacingX.dist)) {
    snappedMinX = bestDx.minPos;
  } else if (spacingX) {
    snappedMinX = spacingX.pos;
    spacingGuides.push({ axis: "x", segments: spacingX.segments });
  }

  let snappedMinY = b.minY;
  if (bestDy && (!spacingY || bestDy.dist <= spacingY.dist)) {
    snappedMinY = bestDy.minPos;
  } else if (spacingY) {
    snappedMinY = spacingY.pos;
    spacingGuides.push({ axis: "y", segments: spacingY.segments });
  }

  const finalClamped = clampLayerToScreen(
    { ...moving, x: snappedMinX - xOffset, y: snappedMinY - yOffset },
    screenW,
    screenH,
    MIN_LAYER_SIZE,
    round,
  );
  const finalRect = { ...moving, x: finalClamped.x, y: finalClamped.y };
  const fb = rotatedBounds(finalRect);

  const xGuides = Array.from(
    new Set(
      xTargets.filter(
        (tVal) => Math.abs(fb.minX - tVal) < 0.75 || Math.abs(fb.cx - tVal) < 0.75 || Math.abs(fb.maxX - tVal) < 0.75,
      ),
    ),
  );
  const yGuides = Array.from(
    new Set(
      yTargets.filter(
        (tVal) => Math.abs(fb.minY - tVal) < 0.75 || Math.abs(fb.cy - tVal) < 0.75 || Math.abs(fb.maxY - tVal) < 0.75,
      ),
    ),
  );

  return {
    x: finalClamped.x,
    y: finalClamped.y,
    xGuides,
    yGuides,
    spacingGuides,
    edgeMargins: computeEdgeMarginGuides(finalRect, others, screenW, screenH, round, false),
  };
}

/**
 * Computes clamped & snapped size/position during resize.
 */
export function computeResizeSnap(
  orig: LayerRect,
  handle: ResizeHandle,
  dx: number,
  dy: number,
  others: LayerRect[],
  screenW: number,
  screenH: number,
  threshold: number,
  opts: { keepAspect: boolean; disableSnap: boolean; round?: boolean },
): ResizeSnapResult {
  const rot = orig.rotation ?? 0;
  const normalizedRot = ((rot % 180) + 180) % 180;
  const axisAligned = normalizedRot < 1e-4 || Math.abs(normalizedRot - 180) < 1e-4;

  let nx = orig.x;
  let ny = orig.y;
  let nw = orig.w;
  let nh = orig.h;

  const hasE = handle.includes("e");
  const hasW = handle.includes("w");
  const hasS = handle.includes("s");
  const hasN = handle.includes("n");

  const rightFixed = orig.x + orig.w;
  const bottomFixed = orig.y + orig.h;

  if (hasE) {
    nw = Math.max(MIN_LAYER_SIZE, Math.round(orig.w + dx));
    if (axisAligned) nw = Math.min(nw, Math.max(MIN_LAYER_SIZE, screenW - nx));
  }
  if (hasS) {
    nh = Math.max(MIN_LAYER_SIZE, Math.round(orig.h + dy));
    if (axisAligned) nh = Math.min(nh, Math.max(MIN_LAYER_SIZE, screenH - ny));
  }
  if (hasW) {
    const rawX = Math.round(orig.x + dx);
    const clampedX = axisAligned
      ? clampNum(rawX, 0, rightFixed - MIN_LAYER_SIZE)
      : Math.min(rawX, rightFixed - MIN_LAYER_SIZE);
    nx = clampedX;
    nw = rightFixed - nx;
  }
  if (hasN) {
    const rawY = Math.round(orig.y + dy);
    const clampedY = axisAligned
      ? clampNum(rawY, 0, bottomFixed - MIN_LAYER_SIZE)
      : Math.min(rawY, bottomFixed - MIN_LAYER_SIZE);
    ny = clampedY;
    nh = bottomFixed - ny;
  }

  const round = Boolean(opts.round);
  const xTargets = collectAxisTargets(others, "x", screenW);
  const yTargets = collectAxisTargets(others, "y", screenH);
  const otherMargins = opts.disableSnap ? [] : measureOtherMargins(others, screenW, screenH, round);

  if (!opts.disableSnap && axisAligned) {
    const bounds = edgeBoundsForBox(
      rotatedBounds({ x: nx, y: ny, w: nw, h: nh, rotation: rot }),
      screenW,
      screenH,
      round,
    );
    if (hasE) {
      const rightEdge = nx + nw;
      const leftMargin = Math.max(0, nx - bounds.minX);
      const candTargets = [...xTargets, bounds.maxX - leftMargin, ...otherMargins.map((o) => bounds.maxX - o.right)];
      let best: { dist: number; target: number } | null = null;
      for (const tVal of candTargets) {
        const dist = Math.abs(rightEdge - tVal);
        const candW = Math.round(tVal - nx);
        if (dist <= threshold && candW >= MIN_LAYER_SIZE && nx + candW <= screenW && (!best || dist < best.dist)) {
          best = { dist, target: Math.round(tVal) };
        }
      }
      if (best) nw = best.target - nx;
    } else if (hasW) {
      const rightMargin = Math.max(0, bounds.maxX - rightFixed);
      const candTargets = [...xTargets, bounds.minX + rightMargin, ...otherMargins.map((o) => bounds.minX + o.left)];
      let best: { dist: number; target: number } | null = null;
      for (const tVal of candTargets) {
        const dist = Math.abs(nx - tVal);
        const candX = Math.round(tVal);
        const candW = rightFixed - candX;
        if (dist <= threshold && candX >= 0 && candW >= MIN_LAYER_SIZE && (!best || dist < best.dist)) {
          best = { dist, target: candX };
        }
      }
      if (best) {
        nx = best.target;
        nw = rightFixed - nx;
      }
    }

    const boundsAfterX = edgeBoundsForBox(
      rotatedBounds({ x: nx, y: ny, w: nw, h: nh, rotation: rot }),
      screenW,
      screenH,
      round,
    );
    if (hasS) {
      const bottomEdge = ny + nh;
      const topMargin = Math.max(0, ny - boundsAfterX.minY);
      const candTargets = [
        ...yTargets,
        boundsAfterX.maxY - topMargin,
        ...otherMargins.map((o) => boundsAfterX.maxY - o.bottom),
      ];
      let best: { dist: number; target: number } | null = null;
      for (const tVal of candTargets) {
        const dist = Math.abs(bottomEdge - tVal);
        const candH = Math.round(tVal - ny);
        if (dist <= threshold && candH >= MIN_LAYER_SIZE && ny + candH <= screenH && (!best || dist < best.dist)) {
          best = { dist, target: Math.round(tVal) };
        }
      }
      if (best) nh = best.target - ny;
    } else if (hasN) {
      const bottomMargin = Math.max(0, boundsAfterX.maxY - bottomFixed);
      const candTargets = [
        ...yTargets,
        boundsAfterX.minY + bottomMargin,
        ...otherMargins.map((o) => boundsAfterX.minY + o.top),
      ];
      let best: { dist: number; target: number } | null = null;
      for (const tVal of candTargets) {
        const dist = Math.abs(ny - tVal);
        const candY = Math.round(tVal);
        const candH = bottomFixed - candY;
        if (dist <= threshold && candY >= 0 && candH >= MIN_LAYER_SIZE && (!best || dist < best.dist)) {
          best = { dist, target: candY };
        }
      }
      if (best) {
        ny = best.target;
        nh = bottomFixed - ny;
      }
    }
  }

  if (opts.keepAspect && orig.w > 0 && orig.h > 0) {
    const aspect = orig.w / orig.h;
    if (handle === "n" || handle === "s") {
      nw = Math.max(MIN_LAYER_SIZE, Math.round(nh * aspect));
    } else {
      nh = Math.max(MIN_LAYER_SIZE, Math.round(nw / aspect));
    }
    if (hasW) nx = rightFixed - nw;
    if (hasN) ny = bottomFixed - nh;
    if (axisAligned) {
      const maxW = hasW ? rightFixed : screenW - nx;
      const maxH = hasN ? bottomFixed : screenH - ny;
      if (nw > maxW || nh > maxH) {
        const k = Math.min(maxW / nw, maxH / nh);
        nw = Math.max(MIN_LAYER_SIZE, Math.floor(nw * k));
        nh = Math.max(MIN_LAYER_SIZE, Math.floor(nh * k));
        if (hasW) nx = rightFixed - nw;
        if (hasN) ny = bottomFixed - nh;
      }
    }
  }

  const clamped = clampLayerToScreen(
    { x: nx, y: ny, w: nw, h: nh, rotation: rot },
    screenW,
    screenH,
    MIN_LAYER_SIZE,
    round,
  );
  const xGuides: number[] = [];
  const yGuides: number[] = [];
  if (!opts.disableSnap && axisAligned) {
    if (hasE && xTargets.some((t) => Math.abs(clamped.x + clamped.w - t) < 0.75)) {
      xGuides.push(clamped.x + clamped.w);
    }
    if (hasW && xTargets.some((t) => Math.abs(clamped.x - t) < 0.75)) {
      xGuides.push(clamped.x);
    }
    if (hasS && yTargets.some((t) => Math.abs(clamped.y + clamped.h - t) < 0.75)) {
      yGuides.push(clamped.y + clamped.h);
    }
    if (hasN && yTargets.some((t) => Math.abs(clamped.y - t) < 0.75)) {
      yGuides.push(clamped.y);
    }
  }

  return {
    ...clamped,
    xGuides,
    yGuides,
    edgeMargins: computeEdgeMarginGuides(
      { ...clamped, rotation: rot },
      others,
      screenW,
      screenH,
      round,
      opts.disableSnap,
    ),
  };
}

/** Normalizes rotation to `(-180, 180]` and optionally snaps to 15° increments. */
export function snapRotation(deg: number, snap15: boolean): number {
  let angle = deg;
  if (snap15) angle = Math.round(angle / 15) * 15;
  else angle = Math.round(angle);
  angle = ((((angle + 180) % 360) + 360) % 360) - 180;
  if (angle === -180) return 180;
  return angle;
}

/** Aligns a layer's bounding box cleanly to the screen edge or center. */
export function alignLayerToScreen(
  layer: LayerRect,
  align: ScreenAlign,
  screenW: number,
  screenH: number,
  round = false,
): { x: number; y: number; w: number; h: number } {
  const b = rotatedBounds(layer);
  const xOff = b.minX - layer.x;
  const yOff = b.minY - layer.y;
  let targetX = layer.x;
  let targetY = layer.y;
  switch (align) {
    case "left":
      targetX = -xOff;
      break;
    case "center":
      targetX = Math.round((screenW - layer.w) / 2);
      break;
    case "right":
      targetX = screenW - b.aabbW - xOff;
      break;
    case "top":
      targetY = -yOff;
      break;
    case "middle":
      targetY = Math.round((screenH - layer.h) / 2);
      break;
    case "bottom":
      targetY = screenH - b.aabbH - yOff;
      break;
    case "equalMargins":
      targetX = Math.round((screenW - layer.w) / 2);
      targetY = Math.round((screenH - layer.h) / 2);
      break;
  }
  return clampLayerToScreen({ ...layer, x: targetX, y: targetY }, screenW, screenH, MIN_LAYER_SIZE, round);
}

/**
 * Places a newly added layer (`w x h`) in the largest free region that fits without overlapping
 * existing layers (respecting the visible circle when `round` is true), scaling the widget down
 * proportionally if needed to fit, or choosing the spot with least overlap when completely full.
 */
export function findNonOverlappingPosition(
  w: number,
  h: number,
  existing: readonly LayerRect[],
  screenW: number,
  screenH: number,
  opts?: { round?: boolean },
): { x: number; y: number; w: number; h: number } {
  const round = Boolean(opts?.round);
  const minW = Math.min(w, Math.max(MIN_LAYER_SIZE, Math.round(screenW * 0.08)));
  const minH = Math.min(h, Math.max(MIN_LAYER_SIZE, Math.round(screenH * 0.08)));
  const baseClamped = clampLayerToScreen({ x: 0, y: 0, w, h, rotation: 0 }, screenW, screenH, MIN_LAYER_SIZE, round);

  if (existing.length === 0) {
    let fw = baseClamped.w;
    let fh = baseClamped.h;
    if (round) {
      const rx = screenW / 2;
      const ry = screenH / 2;
      const norm = Math.hypot(fw / (2 * rx), fh / (2 * ry));
      if (norm > 1.0) {
        fw = Math.max(minW, Math.floor((fw / norm) * 0.96));
        fh = Math.max(minH, Math.floor((fh / norm) * 0.96));
      }
    }
    return clampLayerToScreen(
      { x: Math.round((screenW - fw) / 2), y: Math.round((screenH - fh) / 2), w: fw, h: fh, rotation: 0 },
      screenW,
      screenH,
      MIN_LAYER_SIZE,
      round,
    );
  }

  const boxes = existing.map((l) => rotatedBounds(l));
  const last = existing.at(-1);
  const scales = [1.0, 0.85, 0.72, 0.6, 0.5, 0.42, 0.35, 0.28, 0.22];
  let bestOverlapFallback: { x: number; y: number; w: number; h: number; score: [number, number, number] } | null =
    null;

  for (const s of scales) {
    let bw = Math.max(minW, Math.round(w * s));
    let bh = Math.max(minH, Math.round(h * s));
    if (round) {
      const rx = screenW / 2;
      const ry = screenH / 2;
      const norm = Math.hypot(bw / (2 * rx), bh / (2 * ry));
      if (norm > 0.98) {
        bw = Math.max(minW, Math.floor((bw / norm) * 0.95));
        bh = Math.max(minH, Math.floor((bh / norm) * 0.95));
      }
    } else {
      bw = Math.min(bw, screenW);
      bh = Math.min(bh, screenH);
    }

    const maxX = Math.max(0, screenW - bw);
    const maxY = Math.max(0, screenH - bh);
    const centerX = Math.round(maxX / 2);
    const centerY = Math.round(maxY / 2);

    const xs = new Set<number>([0, centerX, maxX]);
    const ys = new Set<number>([0, centerY, maxY]);
    const steps = 18;
    for (let i = 0; i <= steps; i++) {
      xs.add(Math.round((maxX * i) / steps));
      ys.add(Math.round((maxY * i) / steps));
    }
    const margin = 6;
    for (const b of boxes) {
      xs.add(clampNum(Math.round(b.minX - bw - margin), 0, maxX));
      xs.add(clampNum(Math.round(b.maxX + margin), 0, maxX));
      xs.add(clampNum(Math.round(b.minX), 0, maxX));
      ys.add(clampNum(Math.round(b.minY - bh - margin), 0, maxY));
      ys.add(clampNum(Math.round(b.maxY + margin), 0, maxY));
      ys.add(clampNum(Math.round(b.minY), 0, maxY));
    }
    if (last) {
      xs.add(clampNum(Math.round(last.x + 20), 0, maxX));
      ys.add(clampNum(Math.round(last.y + 20), 0, maxY));
    }

    let bestZeroSpot: { x: number; y: number; clearance: number; centerDist: number } | null = null;

    for (const rawX of xs) {
      for (const rawY of ys) {
        const clamped = round
          ? clampLayerToScreen({ x: rawX, y: rawY, w: bw, h: bh, rotation: 0 }, screenW, screenH, MIN_LAYER_SIZE, true)
          : { x: rawX, y: rawY, w: bw, h: bh };
        const x = clamped.x;
        const y = clamped.y;
        if (round && !isRectInsideCircle(x, y, bw, bh, screenW, screenH, 0)) continue;

        let overlapArea = 0;
        let minClearance = Math.min(x, maxX - x, y, maxY - y);
        let nearDuplicatePenalty = 0;
        const candCx = x + bw / 2;
        const candCy = y + bh / 2;

        if (round) {
          const rx = screenW / 2;
          const ry = screenH / 2;
          const worstD = Math.max(
            Math.hypot((x - rx) / rx, (y - ry) / ry),
            Math.hypot((x + bw - rx) / rx, (y - ry) / ry),
            Math.hypot((x - rx) / rx, (y + bh - ry) / ry),
            Math.hypot((x + bw - rx) / rx, (y + bh - ry) / ry),
          );
          const circleMargin = Math.max(0, (1 - worstD) * Math.min(rx, ry));
          if (circleMargin < minClearance) minClearance = circleMargin;
        }

        for (const b of boxes) {
          const ix = Math.max(0, Math.min(x + bw, b.maxX) - Math.max(x, b.minX));
          const iy = Math.max(0, Math.min(y + bh, b.maxY) - Math.max(y, b.minY));
          overlapArea += ix * iy;

          const gapX = Math.max(0, b.minX - (x + bw), x - b.maxX);
          const gapY = Math.max(0, b.minY - (y + bh), y - b.maxY);
          const gap = Math.hypot(gapX, gapY);
          if (gap < minClearance) minClearance = gap;

          const cDist = Math.hypot(candCx - b.cx, candCy - b.cy);
          if (cDist < 16) nearDuplicatePenalty += 1000;
        }

        const centerDist = Math.hypot(candCx - screenW / 2, candCy - screenH / 2);

        if (overlapArea === 0 && nearDuplicatePenalty === 0) {
          if (
            !bestZeroSpot ||
            minClearance > bestZeroSpot.clearance + 0.5 ||
            (Math.abs(minClearance - bestZeroSpot.clearance) <= 0.5 && centerDist < bestZeroSpot.centerDist)
          ) {
            bestZeroSpot = { x, y, clearance: minClearance, centerDist };
          }
        } else {
          const tuple: [number, number, number] = [overlapArea + nearDuplicatePenalty, -minClearance, centerDist];
          if (
            !bestOverlapFallback ||
            tuple[0] < bestOverlapFallback.score[0] - 0.5 ||
            (Math.abs(tuple[0] - bestOverlapFallback.score[0]) <= 0.5 &&
              (tuple[1] < bestOverlapFallback.score[1] - 0.5 ||
                (Math.abs(tuple[1] - bestOverlapFallback.score[1]) <= 0.5 && tuple[2] < bestOverlapFallback.score[2])))
          ) {
            bestOverlapFallback = { x, y, w: bw, h: bh, score: tuple };
          }
        }
      }
    }

    if (bestZeroSpot) {
      return { x: bestZeroSpot.x, y: bestZeroSpot.y, w: bw, h: bh };
    }
  }

  if (bestOverlapFallback) {
    return clampLayerToScreen(
      {
        x: bestOverlapFallback.x,
        y: bestOverlapFallback.y,
        w: bestOverlapFallback.w,
        h: bestOverlapFallback.h,
        rotation: 0,
      },
      screenW,
      screenH,
      MIN_LAYER_SIZE,
      round,
    );
  }
  return baseClamped;
}
