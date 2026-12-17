import { useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  AlignCenter,
  AlignLeft,
  AlignRight,
  ArrowDown,
  ArrowUp,
  Eye,
  EyeOff,
  Image as ImageIcon,
  Layers,
  Trash2,
  Type,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Segmented } from "@/components/ui/segmented";
import { ColorField } from "@/components/color-field";
import { SensorField, UNIT_TEXT } from "@/components/display-live-controls";
import { ValueSlider } from "@/components/value-slider";
import { useMediaPreview } from "@/hooks/use-media-preview";
import { useLivePreview } from "@/hooks/use-live-preview";
import { useSensors } from "@/hooks/use-sensors";
import { DISPLAY_FITS, effectiveSize, mediaFileName, MediaPicker } from "@/lib/display-utils";
import type { CanvasLayer, DisplayInfo, DisplayMode, FitMode, Rgb, SystemSensorInfo, TextAlign } from "@/types/api";
import { cn } from "cn";

export const CANVAS_MAX_LAYERS = 16;
const SNAP_THRESHOLD = 6;
const MIN_LAYER_SIZE = 12;

interface CanvasEditorProps {
  info: Pick<DisplayInfo, "width" | "height" | "shape" | "rotation_offset">;
  rotation: number;
  deviceId?: string;
  displayId?: string;
  backgroundColor: Rgb;
  layers: CanvasLayer[];
  disabled?: boolean;
  onApply: (backgroundColor: Rgb, layers: CanvasLayer[]) => void;
}

type DragState =
  | {
      kind: "move";
      id: string;
      startX: number;
      startY: number;
      origX: number;
      origY: number;
      w: number;
      h: number;
    }
  | {
      kind: "resize";
      handle: "nw" | "ne" | "sw" | "se";
      id: string;
      startX: number;
      startY: number;
      origX: number;
      origY: number;
      origW: number;
      origH: number;
    };

function newLayerId(): string {
  return `l_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 6)}`;
}

function makeDefaultLayer(kind: "image" | "text" | "sensor", w: number, h: number): CanvasLayer {
  const id = newLayerId();
  if (kind === "image") {
    const lw = Math.round(w * 0.5);
    const lh = Math.round(h * 0.5);
    return {
      id,
      kind: { type: "image", path: "", fit: "cover" },
      x: Math.round((w - lw) / 2),
      y: Math.round((h - lh) / 2),
      w: lw,
      h: lh,
      rotation: 0,
      opacity: 1,
      visible: true,
    };
  }
  if (kind === "text") {
    const lw = Math.round(w * 0.6);
    const lh = Math.max(36, Math.round(h * 0.16));
    return {
      id,
      kind: { type: "text", text: "Hello", font_size: Math.max(16, Math.round(lh * 0.65)), color: "#ffffff", align: "center" },
      x: Math.round((w - lw) / 2),
      y: Math.round((h - lh) / 2),
      w: lw,
      h: lh,
      rotation: 0,
      opacity: 1,
      visible: true,
    };
  }
  const lw = Math.round(w * 0.5);
  const lh = Math.max(40, Math.round(h * 0.18));
  return {
    id,
    kind: {
      type: "sensor",
      sensor: "system:cpu.temp",
      format: null,
      unit: null,
      font_size: Math.max(18, Math.round(lh * 0.7)),
      color: "#00e5ff",
      align: "center",
    },
    x: Math.round((w - lw) / 2),
    y: Math.round((h - lh) / 2),
    w: lw,
    h: lh,
    rotation: 0,
    opacity: 1,
    visible: true,
  };
}

function formatSensorPreview(
  sensorKey: string,
  format: string | null | undefined,
  unitOverride: string | null | undefined,
  sensors: SystemSensorInfo[],
): string {
  const found = sensors.find((s) => s.key === sensorKey.trim());
  const val = found ? String(Math.round(found.value)) : "--";
  const unit = unitOverride?.trim() || (found ? UNIT_TEXT[found.unit] : "");
  const fmt = format?.trim();
  if (fmt) {
    return fmt.replaceAll("{value}", val).replaceAll("{unit}", unit);
  }
  return unit ? `${val}${unit}` : val;
}

function layerSummary(layer: CanvasLayer, t: (k: string) => string): string {
  if (layer.kind.type === "image") {
    return layer.kind.path ? mediaFileName(layer.kind.path) : t("displays.canvas.emptyImage");
  }
  if (layer.kind.type === "text") {
    return layer.kind.text || t("displays.canvas.emptyText");
  }
  return layer.kind.sensor || t("displays.canvas.emptySensor");
}

function LayerKindIcon({ type }: { type: CanvasLayer["kind"]["type"] }) {
  if (type === "image") return <ImageIcon className="size-3.5 shrink-0" />;
  if (type === "text") return <Type className="size-3.5 shrink-0" />;
  return <Activity className="size-3.5 shrink-0" />;
}

function CanvasImagePreview({ path, fit }: { path: string; fit?: FitMode }) {
  const preview = useMediaPreview(path || undefined);
  if (!path || !preview.url) {
    return (
      <div className="flex size-full items-center justify-center border border-dashed border-white/25 bg-white/5 text-white/40">
        <ImageIcon className="size-5" />
      </div>
    );
  }
  const objectFit = fit === "contain" ? "contain" : fit === "stretch" ? "fill" : "cover";
  return <img src={preview.url} alt="" draggable={false} className="size-full select-none" style={{ objectFit }} />;
}

export function CanvasEditor({
  info,
  rotation,
  deviceId,
  displayId,
  backgroundColor,
  layers,
  disabled,
  onApply,
}: CanvasEditorProps) {
  const { t } = useTranslation();
  const sensors = useSensors();
  const size = effectiveSize(info, rotation);
  const round = info.shape === "circle";

  const [localBg, setLocalBg] = useState<Rgb>(backgroundColor);
  const [localLayers, setLocalLayers] = useState<CanvasLayer[]>(layers);
  const [selectedId, setSelectedId] = useState<string | null>(() => layers.at(-1)?.id ?? null);
  const [showBackendPreview, setShowBackendPreview] = useState(false);
  const [snapGuides, setSnapGuides] = useState<{ x: boolean; y: boolean }>({ x: false, y: false });

  const stageRef = useRef<HTMLDivElement>(null);
  const [stageWidth, setStageWidth] = useState(320);
  const dragRef = useRef<DragState | null>(null);

  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const updateWidth = () => {
      const w = el.clientWidth;
      if (w > 0) setStageWidth(w);
    };
    updateWidth();
    const ro = new ResizeObserver(updateWidth);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const scale = stageWidth / Math.max(1, size.width);

  const dirty = useMemo(
    () => localBg !== backgroundColor || JSON.stringify(localLayers) !== JSON.stringify(layers),
    [localBg, localLayers, backgroundColor, layers],
  );

  const previewMode: DisplayMode | undefined = showBackendPreview
    ? { mode: "canvas", background_color: localBg, layers: localLayers }
    : undefined;
  const backendFrame = useLivePreview(
    deviceId && displayId ? { device: deviceId, display: displayId } : undefined,
    previewMode,
    rotation,
  );

  const selectedLayer = useMemo(
    () => localLayers.find((l) => l.id === selectedId) ?? null,
    [localLayers, selectedId],
  );

  const addLayer = (kind: "image" | "text" | "sensor") => {
    if (disabled || localLayers.length >= CANVAS_MAX_LAYERS) return;
    const next = makeDefaultLayer(kind, size.width, size.height);
    setLocalLayers((prev) => [...prev, next]);
    setSelectedId(next.id);
  };

  const updateLayer = (id: string, patch: Partial<CanvasLayer>) => {
    setLocalLayers((prev) => prev.map((l) => (l.id === id ? { ...l, ...patch } : l)));
  };

  const updateLayerKind = (id: string, updater: (k: CanvasLayer["kind"]) => CanvasLayer["kind"]) => {
    setLocalLayers((prev) => prev.map((l) => (l.id === id ? { ...l, kind: updater(l.kind) } : l)));
  };

  const moveLayer = (id: string, delta: -1 | 1) => {
    // delta = 1 moves toward top (end of array), -1 moves toward bottom (start of array)
    setLocalLayers((prev) => {
      const idx = prev.findIndex((l) => l.id === id);
      if (idx < 0) return prev;
      const target = idx + delta;
      if (target < 0 || target >= prev.length) return prev;
      const copy = [...prev];
      const [item] = copy.splice(idx, 1);
      copy.splice(target, 0, item);
      return copy;
    });
  };

  const deleteLayer = (id: string) => {
    setLocalLayers((prev) => {
      const next = prev.filter((l) => l.id !== id);
      if (selectedId === id) {
        setSelectedId(next.at(-1)?.id ?? null);
      }
      return next;
    });
  };

  useEffect(() => {
    const onPointerMove = (e: PointerEvent) => {
      const d = dragRef.current;
      if (!d) return;
      const dx = (e.clientX - d.startX) / scale;
      const dy = (e.clientY - d.startY) / scale;

      if (d.kind === "move") {
        let nx = Math.round(d.origX + dx);
        let ny = Math.round(d.origY + dy);
        const cx = nx + d.w / 2;
        const cy = ny + d.h / 2;
        const snapX = Math.abs(cx - size.width / 2) <= SNAP_THRESHOLD;
        const snapY = Math.abs(cy - size.height / 2) <= SNAP_THRESHOLD;
        if (snapX) nx = Math.round(size.width / 2 - d.w / 2);
        if (snapY) ny = Math.round(size.height / 2 - d.h / 2);
        setSnapGuides({ x: snapX, y: snapY });
        setLocalLayers((prev) => prev.map((l) => (l.id === d.id ? { ...l, x: nx, y: ny } : l)));
      } else {
        let nx = d.origX;
        let ny = d.origY;
        let nw = d.origW;
        let nh = d.origH;
        if (d.handle.includes("e")) nw = Math.max(MIN_LAYER_SIZE, Math.round(d.origW + dx));
        if (d.handle.includes("s")) nh = Math.max(MIN_LAYER_SIZE, Math.round(d.origH + dy));
        if (d.handle.includes("w")) {
          const nextW = Math.max(MIN_LAYER_SIZE, Math.round(d.origW - dx));
          nx = Math.round(d.origX + (d.origW - nextW));
          nw = nextW;
        }
        if (d.handle.includes("n")) {
          const nextH = Math.max(MIN_LAYER_SIZE, Math.round(d.origH - dy));
          ny = Math.round(d.origY + (d.origH - nextH));
          nh = nextH;
        }
        setLocalLayers((prev) =>
          prev.map((l) => (l.id === d.id ? { ...l, x: nx, y: ny, w: nw, h: nh } : l)),
        );
      }
    };
    const onPointerUp = () => {
      if (dragRef.current) {
        dragRef.current = null;
        setSnapGuides({ x: false, y: false });
      }
    };
    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
    };
  }, [scale, size.width, size.height]);

  const startMove = (e: React.PointerEvent, layer: CanvasLayer) => {
    if (disabled || showBackendPreview) return;
    e.stopPropagation();
    setSelectedId(layer.id);
    dragRef.current = {
      kind: "move",
      id: layer.id,
      startX: e.clientX,
      startY: e.clientY,
      origX: layer.x,
      origY: layer.y,
      w: layer.w,
      h: layer.h,
    };
  };

  const startResize = (e: React.PointerEvent, layer: CanvasLayer, handle: "nw" | "ne" | "sw" | "se") => {
    if (disabled || showBackendPreview) return;
    e.stopPropagation();
    setSelectedId(layer.id);
    dragRef.current = {
      kind: "resize",
      handle,
      id: layer.id,
      startX: e.clientX,
      startY: e.clientY,
      origX: layer.x,
      origY: layer.y,
      origW: layer.w,
      origH: layer.h,
    };
  };

  return (
    <div className="flex flex-col gap-3 rounded-lg border border-border bg-card/40 p-3">
      {/* Top toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-2.5">
        <div className="flex flex-wrap items-center gap-3">
          <ColorField
            label={t("displays.canvas.backgroundColor")}
            value={localBg}
            onChange={setLocalBg}
          />
          <span className="font-mono text-xs text-muted-foreground">
            {size.width} × {size.height}
          </span>
        </div>
        <div className="flex flex-wrap items-center gap-2">
          <Button
            type="button"
            variant={showBackendPreview ? "secondary" : "outline"}
            size="sm"
            disabled={disabled || !deviceId || !displayId}
            onClick={() => setShowBackendPreview((v) => !v)}
          >
            {showBackendPreview ? t("displays.canvas.editCanvas") : t("displays.canvas.backendPreview")}
          </Button>
          <Button
            type="button"
            variant="default"
            size="sm"
            disabled={disabled}
            onClick={() => onApply(localBg, localLayers)}
          >
            {dirty ? t("displays.canvas.applyDirty") : t("displays.canvas.apply")}
          </Button>
        </div>
      </div>

      {/* 3-column editor layout */}
      <div className="grid grid-cols-1 gap-3 lg:grid-cols-[200px_minmax(0,1fr)_240px]">
        {/* Left: Layer list */}
        <div className="flex flex-col gap-2">
          <div className="flex items-center justify-between">
            <span className="flex items-center gap-1.5 text-xs font-medium text-text-secondary">
              <Layers className="size-3.5" />
              {t("displays.canvas.layers")} ({localLayers.length}/{CANVAS_MAX_LAYERS})
            </span>
          </div>
          <div className="grid grid-cols-3 gap-1">
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-7 px-1.5 text-[11px]"
              disabled={disabled || localLayers.length >= CANVAS_MAX_LAYERS}
              onClick={() => addLayer("image")}
              title={t("displays.canvas.addImage")}
            >
              <ImageIcon className="mr-1 size-3" />
              {t("displays.canvas.imageShort")}
            </Button>
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-7 px-1.5 text-[11px]"
              disabled={disabled || localLayers.length >= CANVAS_MAX_LAYERS}
              onClick={() => addLayer("text")}
              title={t("displays.canvas.addText")}
            >
              <Type className="mr-1 size-3" />
              {t("displays.canvas.textShort")}
            </Button>
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-7 px-1.5 text-[11px]"
              disabled={disabled || localLayers.length >= CANVAS_MAX_LAYERS}
              onClick={() => addLayer("sensor")}
              title={t("displays.canvas.addSensor")}
            >
              <Activity className="mr-1 size-3" />
              {t("displays.canvas.sensorShort")}
            </Button>
          </div>

          <div className="flex max-h-72 flex-col gap-1 overflow-y-auto pr-0.5">
            {localLayers.length === 0 && (
              <p className="py-4 text-center text-xs text-muted-foreground">{t("displays.canvas.noLayers")}</p>
            )}
            {localLayers.toReversed().map((layer, revIdx) => {
              const actualIdx = localLayers.length - 1 - revIdx;
              const isSelected = layer.id === selectedId;
              const visible = layer.visible !== false;
              return (
                <div
                  key={layer.id}
                  role="button"
                  tabIndex={0}
                  onClick={() => setSelectedId(layer.id)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      setSelectedId(layer.id);
                    }
                  }}
                  className={cn(
                    "flex cursor-pointer items-center gap-1 rounded-md border px-2 py-1.5 text-xs transition-colors",
                    isSelected
                      ? "border-ring bg-popover text-foreground"
                      : "border-border bg-card/60 text-text-secondary hover:text-foreground",
                    !visible && "opacity-50",
                  )}
                >
                  <LayerKindIcon type={layer.kind.type} />
                  <span className="min-w-0 flex-1 truncate">{layerSummary(layer, t)}</span>
                  <button
                    type="button"
                    className="rounded p-0.5 hover:bg-muted"
                    title={visible ? t("displays.canvas.hide") : t("displays.canvas.show")}
                    onClick={(e) => {
                      e.stopPropagation();
                      updateLayer(layer.id, { visible: !visible });
                    }}
                  >
                    {visible ? <Eye className="size-3" /> : <EyeOff className="size-3" />}
                  </button>
                  <button
                    type="button"
                    className="rounded p-0.5 hover:bg-muted disabled:opacity-30"
                    disabled={actualIdx === localLayers.length - 1}
                    title={t("displays.canvas.moveUp")}
                    onClick={(e) => {
                      e.stopPropagation();
                      moveLayer(layer.id, 1);
                    }}
                  >
                    <ArrowUp className="size-3" />
                  </button>
                  <button
                    type="button"
                    className="rounded p-0.5 hover:bg-muted disabled:opacity-30"
                    disabled={actualIdx === 0}
                    title={t("displays.canvas.moveDown")}
                    onClick={(e) => {
                      e.stopPropagation();
                      moveLayer(layer.id, -1);
                    }}
                  >
                    <ArrowDown className="size-3" />
                  </button>
                  <button
                    type="button"
                    className="rounded p-0.5 text-destructive/80 hover:bg-destructive/15 hover:text-destructive"
                    title={t("displays.canvas.delete")}
                    onClick={(e) => {
                      e.stopPropagation();
                      deleteLayer(layer.id);
                    }}
                  >
                    <Trash2 className="size-3" />
                  </button>
                </div>
              );
            })}
          </div>
        </div>

        {/* Center: Interactive canvas stage */}
        <div className="flex items-center justify-center rounded-lg bg-[#0F0F11] p-3">
          <div
            ref={stageRef}
            onPointerDown={() => setSelectedId(null)}
            className={cn(
              "relative select-none overflow-hidden border border-border-subtle",
              !round && "rounded-md",
            )}
            style={{
              width: size.width / size.height > 1.6 ? "min(560px, 100%)" : "min(340px, 100%)",
              aspectRatio: `${size.width} / ${size.height}`,
              borderRadius: round ? "50%" : undefined,
              backgroundColor: localBg,
            }}
          >
            {showBackendPreview ? (
              backendFrame ? (
                <img src={backendFrame} alt={t("displays.preview")} className="size-full object-fill" />
              ) : (
                <div className="flex size-full items-center justify-center text-xs text-muted-foreground">
                  {t("displays.canvas.renderingPreview")}
                </div>
              )
            ) : (
              <>
                {localLayers.map((layer) => {
                  if (layer.visible === false) return null;
                  const isSelected = layer.id === selectedId;
                  const opacity = layer.opacity ?? 1;
                  const rot = layer.rotation ?? 0;
                  const justify =
                    layer.kind.type !== "image"
                      ? layer.kind.align === "left"
                        ? "flex-start"
                        : layer.kind.align === "right"
                          ? "flex-end"
                          : "center"
                      : "center";

                  return (
                    <div
                      key={layer.id}
                      onPointerDown={(e) => startMove(e, layer)}
                      className={cn(
                        "absolute cursor-move",
                        isSelected && "ring-1 ring-cyan-400",
                      )}
                      style={{
                        left: layer.x * scale,
                        top: layer.y * scale,
                        width: layer.w * scale,
                        height: layer.h * scale,
                        opacity,
                        transform: rot ? `rotate(${rot}deg)` : undefined,
                        transformOrigin: "center center",
                      }}
                    >
                      {layer.kind.type === "image" ? (
                        <CanvasImagePreview path={layer.kind.path} fit={layer.kind.fit} />
                      ) : (
                        <div
                          className="flex size-full items-center overflow-hidden whitespace-nowrap font-bold leading-none"
                          style={{
                            justifyContent: justify,
                            fontSize: Math.max(6, (layer.kind.font_size ?? 24) * scale),
                            color: layer.kind.color ?? "#ffffff",
                          }}
                        >
                          {layer.kind.type === "text"
                            ? layer.kind.text
                            : formatSensorPreview(
                                layer.kind.sensor,
                                layer.kind.format,
                                layer.kind.unit,
                                sensors,
                              )}
                        </div>
                      )}

                      {isSelected && (
                        <>
                          {(["nw", "ne", "sw", "se"] as const).map((handle) => (
                            <div
                              key={handle}
                              onPointerDown={(e) => startResize(e, layer, handle)}
                              className={cn(
                                "absolute size-2.5 rounded-xs border border-cyan-400 bg-background",
                                handle === "nw" && "-left-1 -top-1 cursor-nwse-resize",
                                handle === "ne" && "-right-1 -top-1 cursor-nesw-resize",
                                handle === "sw" && "-bottom-1 -left-1 cursor-nesw-resize",
                                handle === "se" && "-bottom-1 -right-1 cursor-nwse-resize",
                              )}
                            />
                          ))}
                        </>
                      )}
                    </div>
                  );
                })}

                {snapGuides.x && (
                  <div className="pointer-events-none absolute inset-y-0 left-1/2 w-px -translate-x-1/2 bg-cyan-400/70" />
                )}
                {snapGuides.y && (
                  <div className="pointer-events-none absolute inset-x-0 top-1/2 h-px -translate-y-1/2 bg-cyan-400/70" />
                )}
              </>
            )}
          </div>
        </div>

        {/* Right: Layer properties */}
        <div className="flex flex-col gap-2.5">
          {!selectedLayer ? (
            <p className="py-6 text-center text-xs text-muted-foreground">
              {t("displays.canvas.selectLayerHint")}
            </p>
          ) : (
            <>
              <div className="grid grid-cols-2 gap-2">
                <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
                  <span>X</span>
                  <Input
                    aria-label="X"
                    type="number"
                    className="h-7 font-mono text-xs"
                    value={Math.round(selectedLayer.x)}
                    onChange={(e) => updateLayer(selectedLayer.id, { x: Number(e.target.value) || 0 })}
                  />
                </div>
                <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
                  <span>Y</span>
                  <Input
                    aria-label="Y"
                    type="number"
                    className="h-7 font-mono text-xs"
                    value={Math.round(selectedLayer.y)}
                    onChange={(e) => updateLayer(selectedLayer.id, { y: Number(e.target.value) || 0 })}
                  />
                </div>
                <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
                  <span>{t("displays.canvas.width")}</span>
                  <Input
                    aria-label={t("displays.canvas.width")}
                    type="number"
                    min={MIN_LAYER_SIZE}
                    className="h-7 font-mono text-xs"
                    value={Math.round(selectedLayer.w)}
                    onChange={(e) =>
                      updateLayer(selectedLayer.id, { w: Math.max(MIN_LAYER_SIZE, Number(e.target.value) || MIN_LAYER_SIZE) })
                    }
                  />
                </div>
                <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
                  <span>{t("displays.canvas.height")}</span>
                  <Input
                    aria-label={t("displays.canvas.height")}
                    type="number"
                    min={MIN_LAYER_SIZE}
                    className="h-7 font-mono text-xs"
                    value={Math.round(selectedLayer.h)}
                    onChange={(e) =>
                      updateLayer(selectedLayer.id, { h: Math.max(MIN_LAYER_SIZE, Number(e.target.value) || MIN_LAYER_SIZE) })
                    }
                  />
                </div>
              </div>

              <ValueSlider
                label={t("displays.canvas.opacity")}
                value={Math.round((selectedLayer.opacity ?? 1) * 100)}
                min={0}
                max={100}
                onChange={(v) => updateLayer(selectedLayer.id, { opacity: v / 100 })}
              />

              <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
                <span>{t("displays.canvas.rotation")}</span>
                <Input
                  aria-label={t("displays.canvas.rotation")}
                  type="number"
                  min={-360}
                  max={360}
                  className="h-7 font-mono text-xs"
                  value={Math.round(selectedLayer.rotation ?? 0)}
                  onChange={(e) => updateLayer(selectedLayer.id, { rotation: Number(e.target.value) || 0 })}
                />
              </div>

              {selectedLayer.kind.type === "image" && (
                <div className="flex flex-col gap-2 border-t border-border pt-2">
                  <MediaPicker
                    path={selectedLayer.kind.path}
                    disabled={disabled}
                    onPick={(p) =>
                      updateLayerKind(selectedLayer.id, (k) => (k.type === "image" ? { ...k, path: p } : k))
                    }
                  />
                  <Segmented<FitMode>
                    ariaLabel={t("displays.fit")}
                    value={selectedLayer.kind.fit ?? "cover"}
                    onChange={(fit) =>
                      updateLayerKind(selectedLayer.id, (k) => (k.type === "image" ? { ...k, fit } : k))
                    }
                    options={DISPLAY_FITS.map((f) => ({ value: f.value, label: t(`displays.${f.key}`) }))}
                  />
                </div>
              )}

              {selectedLayer.kind.type === "text" && (
                <div className="flex flex-col gap-2 border-t border-border pt-2">
                  <label className="flex flex-col gap-1 text-[11px] text-text-secondary">
                    {t("displays.canvas.textContent")}
                    <Input
                      className="h-7 text-xs"
                      value={selectedLayer.kind.text}
                      onChange={(e) =>
                        updateLayerKind(selectedLayer.id, (k) =>
                          k.type === "text" ? { ...k, text: e.target.value } : k,
                        )
                      }
                    />
                  </label>
                  <div className="grid grid-cols-2 gap-2">
                    <label className="flex flex-col gap-1 text-[11px] text-text-secondary">
                      {t("displays.canvas.fontSize")}
                      <Input
                        type="number"
                        min={6}
                        max={400}
                        className="h-7 font-mono text-xs"
                        value={Math.round(selectedLayer.kind.font_size ?? 24)}
                        onChange={(e) =>
                          updateLayerKind(selectedLayer.id, (k) =>
                            k.type === "text" ? { ...k, font_size: Math.max(6, Number(e.target.value) || 24) } : k,
                          )
                        }
                      />
                    </label>
                    <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
                      <span>{t("displays.canvas.textColor")}</span>
                      <ColorField
                        label={t("displays.canvas.textColor")}
                        value={selectedLayer.kind.color ?? "#ffffff"}
                        onChange={(color) =>
                          updateLayerKind(selectedLayer.id, (k) =>
                            k.type === "text" ? { ...k, color } : k,
                          )
                        }
                      />
                    </div>
                  </div>
                  <Segmented<TextAlign>
                    ariaLabel={t("displays.canvas.align")}
                    value={selectedLayer.kind.align ?? "center"}
                    onChange={(align) =>
                      updateLayerKind(selectedLayer.id, (k) =>
                        k.type === "text" ? { ...k, align } : k,
                      )
                    }
                    options={[
                      { value: "left", label: "", icon: <AlignLeft /> },
                      { value: "center", label: "", icon: <AlignCenter /> },
                      { value: "right", label: "", icon: <AlignRight /> },
                    ]}
                  />
                </div>
              )}

              {selectedLayer.kind.type === "sensor" && (
                <div className="flex flex-col gap-2 border-t border-border pt-2">
                  <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
                    <span>{t("displays.sensor")}</span>
                    <SensorField
                      value={selectedLayer.kind.sensor}
                      onChange={(sensor) =>
                        updateLayerKind(selectedLayer.id, (k) =>
                          k.type === "sensor" ? { ...k, sensor } : k,
                        )
                      }
                      sensors={sensors}
                      label={t("displays.sensor")}
                      disabled={disabled}
                    />
                  </div>
                  <div className="grid grid-cols-2 gap-2">
                    <label className="flex flex-col gap-1 text-[11px] text-text-secondary">
                      {t("displays.canvas.format")}
                      <Input
                        className="h-7 font-mono text-xs"
                        placeholder="{value}{unit}"
                        value={selectedLayer.kind.format ?? ""}
                        onChange={(e) =>
                          updateLayerKind(selectedLayer.id, (k) =>
                            k.type === "sensor" ? { ...k, format: e.target.value || null } : k,
                          )
                        }
                      />
                    </label>
                    <label className="flex flex-col gap-1 text-[11px] text-text-secondary">
                      {t("displays.canvas.unit")}
                      <Input
                        className="h-7 font-mono text-xs"
                        placeholder="°C"
                        value={selectedLayer.kind.unit ?? ""}
                        onChange={(e) =>
                          updateLayerKind(selectedLayer.id, (k) =>
                            k.type === "sensor" ? { ...k, unit: e.target.value || null } : k,
                          )
                        }
                      />
                    </label>
                  </div>
                  <div className="grid grid-cols-2 gap-2">
                    <label className="flex flex-col gap-1 text-[11px] text-text-secondary">
                      {t("displays.canvas.fontSize")}
                      <Input
                        type="number"
                        min={6}
                        max={400}
                        className="h-7 font-mono text-xs"
                        value={Math.round(selectedLayer.kind.font_size ?? 24)}
                        onChange={(e) =>
                          updateLayerKind(selectedLayer.id, (k) =>
                            k.type === "sensor" ? { ...k, font_size: Math.max(6, Number(e.target.value) || 24) } : k,
                          )
                        }
                      />
                    </label>
                    <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
                      <span>{t("displays.canvas.textColor")}</span>
                      <ColorField
                        label={t("displays.canvas.textColor")}
                        value={selectedLayer.kind.color ?? "#ffffff"}
                        onChange={(color) =>
                          updateLayerKind(selectedLayer.id, (k) =>
                            k.type === "sensor" ? { ...k, color } : k,
                          )
                        }
                      />
                    </div>
                  </div>
                  <Segmented<TextAlign>
                    ariaLabel={t("displays.canvas.align")}
                    value={selectedLayer.kind.align ?? "center"}
                    onChange={(align) =>
                      updateLayerKind(selectedLayer.id, (k) =>
                        k.type === "sensor" ? { ...k, align } : k,
                      )
                    }
                    options={[
                      { value: "left", label: "", icon: <AlignLeft /> },
                      { value: "center", label: "", icon: <AlignCenter /> },
                      { value: "right", label: "", icon: <AlignRight /> },
                    ]}
                  />
                </div>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
