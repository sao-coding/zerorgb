import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useTranslation } from "react-i18next";
import { toMonitorRect, type Point } from "@/lib/region";

/** Smallest selection (CSS px) that counts as a drag rather than a click. */
const MIN_SIZE = 4;

/**
 * Content of the full-monitor overlay window: a dimmed screen where the user drags a rectangle.
 * Mouse-up or Enter confirms, Esc or a right click cancels. The result goes to the backend in
 * physical pixels relative to the monitor.
 */
export function RegionPicker() {
  const { t } = useTranslation();
  const [drag, setDrag] = useState<{ from: Point; to: Point } | null>(null);
  const monitor = useRef<[number, number] | null>(null);
  const dragRef = useRef(drag);
  dragRef.current = drag;

  useEffect(() => {
    document.documentElement.style.background = "transparent";
    document.body.style.background = "transparent";
    void invoke<[number, number] | null>("region_pick_monitor").then((m) => {
      monitor.current = m;
    });
  }, []);

  const finish = (rect: [number, number, number, number] | null) => {
    void invoke("finish_region_pick", { rect });
  };

  const confirm = () => {
    const d = dragRef.current;
    if (!d) return;
    const [mw, mh] = monitor.current ?? [window.innerWidth, window.innerHeight];
    const rect = toMonitorRect(d.from, d.to, { width: window.innerWidth, height: window.innerHeight }, { width: mw, height: mh });
    if (Math.abs(d.from.x - d.to.x) < MIN_SIZE || Math.abs(d.from.y - d.to.y) < MIN_SIZE) return;
    finish(rect);
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") finish(null);
      else if (e.key === "Enter") confirm();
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
  const label = (() => {
    if (!drag) return "";
    const [mw, mh] = monitor.current ?? [window.innerWidth, window.innerHeight];
    const [, , w, h] = toMonitorRect(drag.from, drag.to, { width: window.innerWidth, height: window.innerHeight }, { width: mw, height: mh });
    return `${w} \u00d7 ${h}`;
  })();

  return (
    <div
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
        if (e.buttons & 1 && dragRef.current) setDrag({ from: dragRef.current.from, to: { x: e.clientX, y: e.clientY } });
      }}
      onMouseUp={(e) => {
        if (e.button !== 0 || !dragRef.current) return;
        dragRef.current = { from: dragRef.current.from, to: { x: e.clientX, y: e.clientY } };
        confirm();
      }}
    >
      {!drag && (
        <div className="pointer-events-none absolute top-6 left-1/2 -translate-x-1/2 rounded-md bg-black/70 px-3 py-1.5 text-sm text-white">
          {t("lighting.rect.pickHint")}
        </div>
      )}
      {box && (
        <div
          className="absolute border border-white"
          style={{ ...box, boxShadow: "0 0 0 100vmax rgba(0,0,0,0.45)" }}
        >
          <span className="absolute top-full left-0 mt-1 rounded bg-black/70 px-1.5 py-0.5 text-xs whitespace-nowrap text-white tabular-nums">
            {label}
          </span>
        </div>
      )}
    </div>
  );
}
