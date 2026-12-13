import { useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { PaintBucket } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { ColorField } from "@/components/color-field";
import { useDebouncedCallback } from "@/hooks/use-debounced-callback";
import { readZoneColors } from "@/lib/api";
import { send } from "@/store/app-store";
import type { LightingMode, Target, ZoneInfo } from "@/types/api";
import { cn } from "cn";

const BLACK = "#000000";
const SEND_DEBOUNCE_MS = 300;
const DRAG_THRESHOLD_PX = 4;
const PAD = 2;

interface Box {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

/** Colours to start from: the zone's direct colours, else its static colour, else black. */
export function seedColors(mode: LightingMode | undefined, count: number): string[] {
  if (mode?.mode === "direct" && mode.colors.length === count) return [...mode.colors];
  if (mode?.mode === "static") return Array<string>(count).fill(mode.color);
  return Array<string>(count).fill(BLACK);
}

/** Last keyboard read per device+zone, so reopening the editor starts from a real picture. */
const readCache = new Map<string, string[]>();
const cacheKey = (deviceId: string, zoneId: string) => `${deviceId}#${zoneId}`;

/** The last colours read from the device for this zone, if they still fit `count` LEDs. */
export function cachedZoneColors(deviceId: string, zoneId: string, count: number): string[] | undefined {
  const c = readCache.get(cacheKey(deviceId, zoneId));
  return c && c.length === count ? [...c] : undefined;
}

function labelColor(hex: string): string {
  const m = /^#?([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(hex);
  if (!m) return "#fff";
  const [r, g, b] = [m[1], m[2], m[3]].map((h) => parseInt(h, 16));
  return 0.299 * r + 0.587 * g + 0.114 * b > 140 ? "#111" : "#fff";
}

/**
 * Per-key colour editor for a zone that declares `led_info`. Keys are drawn from their rectangles
 * (arbitrary units, scaled to the width); edits are sent as one `direct` mode, debounced.
 */
export function PerKeyEditor({
  zone,
  target,
  deviceId,
  seedMode,
  readOnOpen,
  disabled,
}: {
  zone: ZoneInfo;
  target: Target;
  deviceId: string;
  /** Mode to seed the colours from when the editor opens. */
  seedMode: LightingMode | undefined;
  /**
   * Read the colours the device shows in the background and swap them in unless the user already
   * edited. The editor never waits for it: it opens on the local seed.
   */
  readOnOpen?: boolean;
  disabled?: boolean;
}) {
  const { t } = useTranslation();
  const info = zone.led_info ?? [];
  const [colors, setColors] = useState<string[]>(() => {
    if (seedMode?.mode === "direct" || seedMode?.mode === "static") return seedColors(seedMode, info.length);
    return cachedZoneColors(deviceId, zone.id, info.length) ?? seedColors(undefined, info.length);
  });
  const edited = useRef(false);
  const [reading, setReading] = useState(!!readOnOpen);
  const [selected, setSelected] = useState<Set<number>>(() => new Set());
  const [pick, setPick] = useState("#ffffff");
  const [box, setBox] = useState<Box | null>(null);
  const svgRef = useRef<SVGSVGElement>(null);
  const drag = useRef<{ x: number; y: number; hit: number; additive: boolean; moved: boolean } | null>(null);

  const bounds = useMemo(() => {
    let x1 = 0;
    let y1 = 0;
    let x0 = Infinity;
    let y0 = Infinity;
    for (const k of info) {
      x0 = Math.min(x0, k.x);
      y0 = Math.min(y0, k.y);
      x1 = Math.max(x1, k.x + k.w);
      y1 = Math.max(y1, k.y + k.h);
    }
    if (!isFinite(x0)) return { x0: 0, y0: 0, w: 1, h: 1 };
    return { x0, y0, w: x1 - x0, h: y1 - y0 };
  }, [info]);
  // Key gap: a fraction of the median key size, so rectangles do not touch.
  const gap = useMemo(() => {
    const sizes = info.map((k) => Math.min(k.w, k.h)).sort((a, b) => a - b);
    return (sizes[Math.floor(sizes.length / 2)] ?? 10) * 0.06;
  }, [info]);

  const commit = useDebouncedCallback((next: string[]) => {
    if (disabled) return;
    void send({ cmd: "set_lighting", target, mode: { mode: "direct", colors: next } }, deviceId);
  }, SEND_DEBOUNCE_MS);

  useEffect(() => {
    if (!readOnOpen) return;
    let live = true;
    const count = info.length;
    readZoneColors(deviceId, zone.id)
      .then((c) => (c && c.length === count && c.some((x) => x.toLowerCase() !== BLACK) ? c : null))
      .catch(() => null)
      .then((c) => {
        if (!live) return;
        setReading(false);
        if (!c) return;
        readCache.set(cacheKey(deviceId, zone.id), c);
        if (edited.current) return;
        setColors(c);
        void send({ cmd: "set_lighting", target, mode: { mode: "direct", colors: c } }, deviceId);
      });
    return () => {
      live = false;
    };
    // Once per open editor.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const apply = (next: string[]) => {
    edited.current = true;
    setColors(next);
    commit(next);
  };

  const paint = (hex: string, indices: Iterable<number>) => {
    const next = [...colors];
    for (const i of indices) next[i] = hex;
    apply(next);
  };

  const toSvg = (e: { clientX: number; clientY: number }) => {
    const svg = svgRef.current;
    const ctm = svg?.getScreenCTM();
    if (!svg || !ctm) return { x: 0, y: 0 };
    const p = new DOMPoint(e.clientX, e.clientY).matrixTransform(ctm.inverse());
    return { x: p.x, y: p.y };
  };

  const hitTest = (p: { x: number; y: number }) =>
    info.findIndex(
      (k) => p.x >= k.x - bounds.x0 && p.x <= k.x - bounds.x0 + k.w && p.y >= k.y - bounds.y0 && p.y <= k.y - bounds.y0 + k.h,
    );

  const onPointerDown = (e: ReactPointerEvent<SVGSVGElement>) => {
    if (e.button !== 0 || disabled) return;
    const p = toSvg(e);
    drag.current = { x: p.x, y: p.y, hit: hitTest(p), additive: e.ctrlKey || e.shiftKey || e.metaKey, moved: false };
    e.currentTarget.setPointerCapture(e.pointerId);
  };

  const onPointerMove = (e: ReactPointerEvent<SVGSVGElement>) => {
    const d = drag.current;
    if (!d) return;
    const p = toSvg(e);
    const ctm = svgRef.current?.getScreenCTM();
    const scale = ctm ? ctm.a : 1;
    if (!d.moved && Math.hypot(p.x - d.x, p.y - d.y) * scale < DRAG_THRESHOLD_PX) return;
    d.moved = true;
    setBox({ x0: Math.min(d.x, p.x), y0: Math.min(d.y, p.y), x1: Math.max(d.x, p.x), y1: Math.max(d.y, p.y) });
  };

  const onPointerUp = (e: ReactPointerEvent<SVGSVGElement>) => {
    const d = drag.current;
    drag.current = null;
    if (!d) return;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    if (d.moved && box) {
      const inside = new Set<number>();
      info.forEach((k, i) => {
        const x = k.x - bounds.x0;
        const y = k.y - bounds.y0;
        if (x < box.x1 && x + k.w > box.x0 && y < box.y1 && y + k.h > box.y0) inside.add(i);
      });
      setSelected(d.additive ? new Set([...selected, ...inside]) : inside);
    } else if (d.hit >= 0) {
      toggle(d.hit, d.additive);
    } else if (!d.additive) {
      setSelected(new Set());
    }
    setBox(null);
  };

  const toggle = (i: number, additive: boolean) => {
    if (!additive) {
      setSelected(new Set([i]));
      return;
    }
    const next = new Set(selected);
    if (next.has(i)) next.delete(i);
    else next.add(i);
    setSelected(next);
  };

  const onPick = (hex: string) => {
    setPick(hex);
    if (selected.size > 0) paint(hex, selected);
  };

  const allIndices = info.map((_, i) => i);
  const viewW = bounds.w + PAD * 2;
  const viewH = bounds.h + PAD * 2;

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-xs text-muted-foreground" aria-live="polite">
          {t("lighting.perKeySelected", { count: selected.size, total: info.length })}
          {reading && <span className="ml-2">{t("lighting.perKeyReading")}</span>}
        </span>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            variant="outline"
            size="sm"
            disabled={disabled}
            onClick={() => setSelected(new Set(allIndices))}
          >
            {t("workspace.selectAll")}
          </Button>
          <Button
            variant="outline"
            size="sm"
            disabled={disabled}
            onClick={() => setSelected(new Set(allIndices.filter((i) => !selected.has(i))))}
          >
            {t("lighting.perKeyInvert")}
          </Button>
          <Button variant="outline" size="sm" disabled={disabled || selected.size === 0} onClick={() => setSelected(new Set())}>
            {t("workspace.clear")}
          </Button>
          <ColorField label={t("lighting.perKeyColor")} value={pick} showHex={false} onChange={onPick} />
          <Button variant="outline" size="sm" disabled={disabled} onClick={() => paint(pick, allIndices)}>
            <PaintBucket data-icon="inline-start" />
            {t("lighting.perKeyFillAll")}
          </Button>
        </div>
      </div>

      <div className="overflow-x-auto">
      <svg
        ref={svgRef}
        style={{ minWidth: 720 }}
        viewBox={`${-PAD} ${-PAD} ${viewW} ${viewH}`}
        role="group"
        aria-label={t("lighting.perKey")}
        className={cn("w-full touch-none rounded-lg border border-border bg-card select-none", disabled && "opacity-60")}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={() => {
          drag.current = null;
          setBox(null);
        }}
      >
        {info.map((k, i) => {
          const on = selected.has(i);
          const fill = colors[i] ?? BLACK;
          const x = k.x - bounds.x0 + gap;
          const y = k.y - bounds.y0 + gap;
          const w = Math.max(1, k.w - gap * 2);
          const h = Math.max(1, k.h - gap * 2);
          const fontSize = Math.min(h * 0.4, (w / Math.max(1, k.name.length)) * 1.3);
          return (
            <g
              key={i}
              role="button"
              tabIndex={disabled ? -1 : 0}
              aria-pressed={on}
              aria-label={k.name}
              className="outline-none [&:focus-visible>rect]:stroke-ring"
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  toggle(i, e.ctrlKey || e.shiftKey);
                }
              }}
            >
              <rect
                x={x}
                y={y}
                width={w}
                height={h}
                rx={Math.min(w, h) * 0.18}
                fill={fill}
                className={on ? "stroke-foreground" : "stroke-border"}
                strokeWidth={on ? gap * 1.6 : gap * 0.5}
              />
              <text
                x={x + w / 2}
                y={y + h / 2}
                textAnchor="middle"
                dominantBaseline="central"
                fontSize={fontSize}
                fill={labelColor(fill)}
                pointerEvents="none"
              >
                {k.name}
              </text>
            </g>
          );
        })}
        {box && (
          <rect
            x={box.x0}
            y={box.y0}
            width={box.x1 - box.x0}
            height={box.y1 - box.y0}
            className="fill-foreground/10 stroke-foreground"
            strokeWidth={gap * 0.6}
            strokeDasharray={`${gap * 2} ${gap * 2}`}
            pointerEvents="none"
          />
        )}
      </svg>
      </div>
      <p className="text-xs text-muted-foreground">{t("lighting.perKeyHint")}</p>
    </div>
  );
}
