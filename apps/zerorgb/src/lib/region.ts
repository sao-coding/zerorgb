export interface Point {
  x: number;
  y: number;
}
export interface Size {
  width: number;
  height: number;
}

/**
 * Converts a drag between two points of the overlay (CSS pixels of a window of `view` size) into
 * a `[x, y, w, h]` rectangle in physical monitor pixels (`monitor` is the monitor's physical size),
 * clamped to the monitor. The scale comes from the sizes, so any DPI scaling is accounted for.
 */
export function toMonitorRect(a: Point, b: Point, view: Size, monitor: Size): [number, number, number, number] {
  const sx = view.width > 0 ? monitor.width / view.width : 1;
  const sy = view.height > 0 ? monitor.height / view.height : 1;
  const x0 = Math.max(0, Math.min(a.x, b.x));
  const y0 = Math.max(0, Math.min(a.y, b.y));
  const x1 = Math.min(view.width, Math.max(a.x, b.x));
  const y1 = Math.min(view.height, Math.max(a.y, b.y));
  const x = Math.round(x0 * sx);
  const y = Math.round(y0 * sy);
  const w = Math.min(monitor.width - x, Math.round((x1 - x0) * sx));
  const h = Math.min(monitor.height - y, Math.round((y1 - y0) * sy));
  return [x, y, Math.max(0, w), Math.max(0, h)];
}

export type RegionPreset = "full" | "21:9" | "2.39:1" | "16:9" | "4:3" | "16:9-21:9" | "custom";
/** Presets in the order the select lists them. */
export const REGION_PRESETS: RegionPreset[] = ["full", "21:9", "2.39:1", "16:9", "4:3", "16:9-21:9", "custom"];

const RATIO_21_9 = 64 / 27;
const RATIO_SCOPE = 2.39;

const even = (v: number, max: number) => Math.min(Math.max(Math.round(v / 2) * 2, 0), max - (max % 2));

/** Largest `ratio` rectangle centred in a w x h area at (x0, y0); sizes are even. */
function centered(x0: number, y0: number, w: number, h: number, ratio: number): [number, number, number, number] {
  const [rw, rh] = w / h > ratio ? [even(h * ratio, w), h - (h % 2)] : [w - (w % 2), even(w / ratio, h)];
  return [x0 + Math.floor((w - rw) / 2), y0 + Math.floor((h - rh) / 2), rw, rh];
}

/**
 * `[x, y, w, h]` of a preset on a monitor of `width` x `height` physical pixels, or null for
 * "full" / "custom". Mirrors `region_preset_rect` in zerorgb-engine, which resolves it at capture
 * time.
 */
export function presetRect(preset: string, width: number, height: number): [number, number, number, number] | null {
  if (width < 2 || height < 2) return null;
  switch (preset) {
    case "21:9":
      return centered(0, 0, width, height, RATIO_21_9);
    case "2.39:1":
      return centered(0, 0, width, height, RATIO_SCOPE);
    case "16:9":
      return centered(0, 0, width, height, 16 / 9);
    case "4:3":
      return centered(0, 0, width, height, 4 / 3);
    case "16:9-21:9": {
      const [x, y, w, h] = centered(0, 0, width, height, 16 / 9);
      return centered(x, y, w, h, RATIO_21_9);
    }
    default:
      return null;
  }
}
