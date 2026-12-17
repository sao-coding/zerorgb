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
