export const MIN_LAYER_SIZE = 12;

export type ResizeHandle = "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w";
export type ScreenAlign = "left" | "center" | "right" | "top" | "middle" | "bottom";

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
}

export interface ResizeSnapResult {
  x: number;
  y: number;
  w: number;
  h: number;
  xGuides: number[];
  yGuides: number[];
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

/**
 * Clamps a layer's size and position so that its rotated axis-aligned bounding box
 * stays completely inside `[0, screenW] x [0, screenH]`.
 */
export function clampLayerToScreen(
  rect: LayerRect,
  screenW: number,
  screenH: number,
  minSize = MIN_LAYER_SIZE,
): { x: number; y: number; w: number; h: number } {
  const safeMinW = Math.min(minSize, Math.max(1, screenW));
  const safeMinH = Math.min(minSize, Math.max(1, screenH));
  let w = clampNum(Math.round(rect.w), safeMinW, Math.max(safeMinW, screenW));
  let h = clampNum(Math.round(rect.h), safeMinH, Math.max(safeMinH, screenH));
  const rot = rect.rotation ?? 0;
  const normalizedRot = ((rot % 180) + 180) % 180;
  const axisAligned = normalizedRot < 1e-4 || Math.abs(normalizedRot - 180) < 1e-4;

  if (axisAligned) {
    const x = clampNum(Math.round(rect.x), 0, Math.max(0, screenW - w));
    const y = clampNum(Math.round(rect.y), 0, Math.max(0, screenH - h));
    return { x, y, w, h };
  }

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

  const x =
    minAllowedX <= maxAllowedX ? clampNum(Math.round(rect.x), minAllowedX, maxAllowedX) : Math.round((screenW - w) / 2);
  const y =
    minAllowedY <= maxAllowedY ? clampNum(Math.round(rect.y), minAllowedY, maxAllowedY) : Math.round((screenH - h) / 2);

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
): SnapResult {
  const clampedRaw = clampLayerToScreen(moving, screenW, screenH);
  if (disableSnap) {
    return { x: clampedRaw.x, y: clampedRaw.y, xGuides: [], yGuides: [], spacingGuides: [] };
  }

  const b = rotatedBounds({ ...moving, x: clampedRaw.x, y: clampedRaw.y });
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

  let bestDy: { dist: number; minPos: number; guide: number } | null = null;
  for (const tVal of yTargets) {
    for (const a of yAnchors) {
      const dist = Math.abs(a.pos - tVal);
      if (dist <= threshold && (!bestDy || dist < bestDy.dist)) {
        bestDy = { dist, minPos: Math.round(tVal - a.off), guide: tVal };
      }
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
  );
  const fb = rotatedBounds({ ...moving, x: finalClamped.x, y: finalClamped.y });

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
  opts: { keepAspect: boolean; disableSnap: boolean },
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

  const xTargets = collectAxisTargets(others, "x", screenW);
  const yTargets = collectAxisTargets(others, "y", screenH);

  if (!opts.disableSnap && axisAligned) {
    if (hasE) {
      const rightEdge = nx + nw;
      let best: { dist: number; target: number } | null = null;
      for (const tVal of xTargets) {
        const dist = Math.abs(rightEdge - tVal);
        const candW = Math.round(tVal - nx);
        if (dist <= threshold && candW >= MIN_LAYER_SIZE && nx + candW <= screenW && (!best || dist < best.dist)) {
          best = { dist, target: Math.round(tVal) };
        }
      }
      if (best) nw = best.target - nx;
    } else if (hasW) {
      let best: { dist: number; target: number } | null = null;
      for (const tVal of xTargets) {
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

    if (hasS) {
      const bottomEdge = ny + nh;
      let best: { dist: number; target: number } | null = null;
      for (const tVal of yTargets) {
        const dist = Math.abs(bottomEdge - tVal);
        const candH = Math.round(tVal - ny);
        if (dist <= threshold && candH >= MIN_LAYER_SIZE && ny + candH <= screenH && (!best || dist < best.dist)) {
          best = { dist, target: Math.round(tVal) };
        }
      }
      if (best) nh = best.target - ny;
    } else if (hasN) {
      let best: { dist: number; target: number } | null = null;
      for (const tVal of yTargets) {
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

  const clamped = clampLayerToScreen({ x: nx, y: ny, w: nw, h: nh, rotation: rot }, screenW, screenH);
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

  return { ...clamped, xGuides, yGuides };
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
  }
  return clampLayerToScreen({ ...layer, x: targetX, y: targetY }, screenW, screenH);
}

/**
 * Places a newly added layer (`w x h`) in the largest free region that fits without overlapping
 * existing layers, or cleanly offset with minimal overlap when crowded, clamped inside the screen.
 */
export function findNonOverlappingPosition(
  w: number,
  h: number,
  existing: readonly LayerRect[],
  screenW: number,
  screenH: number,
): { x: number; y: number; w: number; h: number } {
  const clampedSize = clampLayerToScreen({ x: 0, y: 0, w, h, rotation: 0 }, screenW, screenH);
  const bw = clampedSize.w;
  const bh = clampedSize.h;
  const maxX = Math.max(0, screenW - bw);
  const maxY = Math.max(0, screenH - bh);
  const centerX = Math.round(maxX / 2);
  const centerY = Math.round(maxY / 2);

  if (existing.length === 0) {
    return { x: centerX, y: centerY, w: bw, h: bh };
  }

  const boxes = existing.map((l) => rotatedBounds(l));
  const last = existing.at(-1);
  const xs = new Set<number>([0, centerX, maxX]);
  const ys = new Set<number>([0, centerY, maxY]);
  const steps = 16;
  for (let i = 0; i <= steps; i++) {
    xs.add(Math.round((maxX * i) / steps));
    ys.add(Math.round((maxY * i) / steps));
  }
  const margin = 8;
  for (const b of boxes) {
    xs.add(clampNum(Math.round(b.minX - bw - margin), 0, maxX));
    xs.add(clampNum(Math.round(b.maxX + margin), 0, maxX));
    xs.add(clampNum(Math.round(b.minX), 0, maxX));
    ys.add(clampNum(Math.round(b.minY - bh - margin), 0, maxY));
    ys.add(clampNum(Math.round(b.maxY + margin), 0, maxY));
    ys.add(clampNum(Math.round(b.minY), 0, maxY));
  }
  if (last) {
    xs.add(clampNum(Math.round(last.x + 24), 0, maxX));
    ys.add(clampNum(Math.round(last.y + 24), 0, maxY));
  }

  let bestX = centerX;
  let bestY = centerY;
  let bestTuple: [number, number, number] | null = null;

  for (const x of xs) {
    for (const y of ys) {
      let overlapArea = 0;
      let minClearance = Math.min(x, maxX - x, y, maxY - y);
      let nearDuplicatePenalty = 0;
      const candCx = x + bw / 2;
      const candCy = y + bh / 2;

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
      // Tuple to MINIMIZE:
      // 1. overlapArea (plus heavy penalty if nearly coincident with an existing layer)
      // 2. negative clearance (maximize breathing room in free region)
      // 3. distance to screen center (natural tie-breaker)
      const primary = overlapArea + nearDuplicatePenalty;
      const secondary = -minClearance;
      const tertiary = centerDist;

      if (
        !bestTuple ||
        primary < bestTuple[0] - 0.5 ||
        (Math.abs(primary - bestTuple[0]) <= 0.5 &&
          (secondary < bestTuple[1] - 0.5 || (Math.abs(secondary - bestTuple[1]) <= 0.5 && tertiary < bestTuple[2])))
      ) {
        bestTuple = [primary, secondary, tertiary];
        bestX = x;
        bestY = y;
      }
    }
  }

  return clampLayerToScreen({ x: bestX, y: bestY, w: bw, h: bh, rotation: 0 }, screenW, screenH);
}
