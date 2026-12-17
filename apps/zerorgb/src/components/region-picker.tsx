import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { toMonitorRect, type Point, type Size } from "@/lib/region";

/** Smallest selection (CSS px) that counts as a drag rather than a click. */
const MIN_SIZE = 4;

interface Drag {
  from: Point;
  to: Point;
}

function finish(rect: [number, number, number, number] | null) {
  void invoke("finish_region_pick", { rect });
}

const view = (): Size => ({ width: window.innerWidth, height: window.innerHeight });
const rectOf = (d: Drag, mon: Size | null) => toMonitorRect(d.from, d.to, view(), mon ?? view());
function confirm(d: Drag | null, mon: Size | null) {
  if (!d || Math.abs(d.from.x - d.to.x) < MIN_SIZE || Math.abs(d.from.y - d.to.y) < MIN_SIZE) return;
  finish(rectOf(d, mon));
}

/**
 * Content of the full-monitor overlay window: a dimmed screen where the user drags a rectangle.
 * Mouse-up or Enter confirms, Esc or a right click cancels. The result goes to the backend in
 * physical pixels relative to the monitor.
 */
export function RegionPicker() {
  const { t } = useTranslation();
  const [drag, setDrag] = useState<Drag | null>(null);
  const [monitor, setMonitor] = useState<Size | null>(null);
  // The latest values for the window-level key handler, which is registered once.
  const live = useRef<{ drag: Drag | null; monitor: Size | null }>({ drag: null, monitor: null });

  useEffect(() => {
    live.current = { drag, monitor };
  }, [drag, monitor]);

  useEffect(() => {
    document.documentElement.style.background = "transparent";
    document.body.style.background = "transparent";
    void invoke<[number, number] | null>("region_pick_monitor").then((m) => {
      if (m) setMonitor({ width: m[0], height: m[1] });
    });
  }, []);


  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") finish(null);
      else if (e.key === "Enter") confirm(live.current.drag, live.current.monitor);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const box = drag && {
    left: Math.min(drag.from.x, drag.to.x),
    top: Math.min(drag.from.y, drag.to.y),
    width: Math.abs(drag.from.x - drag.to.x),
    height: Math.abs(drag.from.y - drag.to.y),
  };
  const [, , w, h] = drag ? rectOf(drag, monitor) : [0, 0, 0, 0];

  return (
    <div
      role="presentation"
      className="fixed inset-0 cursor-crosshair select-none"
      style={{ background: box ? "transparent" : "rgba(0,0,0,0.45)" }}
      onContextMenu={(e) => {
        e.preventDefault();
        finish(null);
      }}
      onMouseDown={(e) => {
        if (e.button !== 0) return;
        const p = { x: e.clientX, y: e.clientY };
        setDrag({ from: p, to: p });
      }}
      onMouseMove={(e) => {
        if (drag && e.buttons & 1) setDrag({ from: drag.from, to: { x: e.clientX, y: e.clientY } });
      }}
      onMouseUp={(e) => {
        if (e.button !== 0 || !drag) return;
        confirm({ from: drag.from, to: { x: e.clientX, y: e.clientY } }, monitor);
      }}
    >
      {!drag && (
        <div className="pointer-events-none absolute top-6 left-1/2 -translate-x-1/2 rounded-md bg-black/70 px-3 py-1.5 text-sm text-white">
          {t("lighting.rect.pickHint")}
        </div>
      )}
      {box && (
        <div className="absolute border border-white" style={{ ...box, boxShadow: "0 0 0 100vmax rgba(0,0,0,0.45)" }}>
          <span className="absolute top-full left-0 mt-1 rounded bg-black/70 px-1.5 py-0.5 text-xs whitespace-nowrap text-white tabular-nums">
            {`${w} \u00D7 ${h}`}
          </span>
        </div>
      )}
    </div>
  );
}
