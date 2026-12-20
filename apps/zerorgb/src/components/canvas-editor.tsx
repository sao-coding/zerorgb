import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useDefaultLayout } from "react-resizable-panels";
import {
  Activity,
  AlignCenterHorizontal,
  AlignCenterVertical,
  AlignEndHorizontal,
  AlignEndVertical,
  AlignStartHorizontal,
  AlignStartVertical,
  ArrowDown,
  ArrowDownToLine,
  ArrowUp,
  ArrowUpToLine,
  Clock,
  Code2,
  Copy,
  Download,
  Eye,
  EyeOff,
  Focus,
  Gauge,
  GripVertical,
  Image as ImageIcon,
  Layers,
  LayoutGrid,
  Lock,
  Plus,
  Redo2,
  RotateCw,
  Save,
  Search,
  Trash2,
  Type,
  Undo2,
  Unlock,
  Upload,
  X,
} from "lucide-react";
import { open, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { ColorField } from "@/components/color-field";
import { CanvasProperties } from "@/components/canvas-properties";
import { DesignsDialog } from "@/components/designs-dialog";
import { HtmlEngineBanner } from "@/components/html-engine-banner";
import { HtmlWidgetEditor } from "@/components/html-widget-editor";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuShortcut,
  ContextMenuSub,
  ContextMenuSubContent,
  ContextMenuSubTrigger,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { Input } from "@/components/ui/input";
import { ResizableHandle, ResizablePanel, ResizablePanelGroup } from "@/components/ui/resizable";
import { Segmented } from "@/components/ui/segmented";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { useHtmlEngine } from "@/hooks/use-html-engine";
import { useSensors } from "@/hooks/use-sensors";
import {
  deleteCanvas,
  displayPreview,
  duplicateCanvas,
  errorMessage,
  exportCanvasDataZip,
  exportCanvasZip,
  importDesignZip,
  listCanvases,
  previewWidgetSample,
  renameCanvas,
  saveCanvas,
} from "@/lib/api";
import {
  alignLayerToScreen,
  clampLayerToScreen,
  computeMoveSnap,
  computeResizeSnap,
  findNonOverlappingPosition,
  isRectInsideCircle,
  MIN_LAYER_SIZE,
  rotatedBounds,
  snapRotation,
  type EdgeMarginGuide,
  type ResizeHandle,
  type RotatedBounds,
  type ScreenAlign,
  type SpacingGuide,
} from "@/lib/canvas-geometry";
import { instantiateTemplate, listDesignTemplates, type DesignTemplate } from "@/lib/design-templates";
import {
  DISPLAY_EXTENSIONS,
  effectiveSize,
  mediaFileName,
  pickCanvasAsset,
  VIDEO_EXTENSIONS,
} from "@/lib/display-utils";
import {
  createHtmlWidget,
  deleteHtmlWidget,
  exportHtmlWidget,
  importHtmlWidget,
  listHtmlWidgets,
  type HtmlWidgetSummary,
} from "@/lib/html-widgets";
import { notify } from "@/lib/notify";
import type { CanvasLayer, DisplayInfo, ParamValue, Rgb, SavedCanvasSummary } from "@/types/api";
import { cn } from "cn";

export const CANVAS_MAX_LAYERS = 24;
const MAX_HISTORY = 60;
const HANDLES: ResizeHandle[] = ["nw", "n", "ne", "e", "se", "s", "sw", "w"];

interface CanvasEditorProps {
  info: Pick<DisplayInfo, "width" | "height" | "shape" | "rotation_offset" | "layers">;
  rotation: number;
  deviceId?: string;
  displayId?: string;
  backgroundColor: Rgb;
  /** Image or GIF drawn dimmed behind the widgets. */
  background: string | null;
  layers: CanvasLayer[];
  disabled?: boolean;
  sameSizeCount: number;
  stageFooter?: ReactNode;
  onApply: (backgroundColor: Rgb, layers: CanvasLayer[], background: string | null) => void;
  onApplySameSize: (backgroundColor: Rgb, layers: CanvasLayer[], background: string | null) => void;
}

interface Snapshot {
  bg: Rgb;
  image: string | null;
  layers: CanvasLayer[];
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
      rotation: number;
      before: Snapshot;
      moved: boolean;
    }
  | {
      kind: "resize";
      handle: ResizeHandle;
      id: string;
      startX: number;
      startY: number;
      origX: number;
      origY: number;
      origW: number;
      origH: number;
      rotation: number;
      before: Snapshot;
      moved: boolean;
    }
  | {
      kind: "rotate";
      id: string;
      centerX: number;
      centerY: number;
      w: number;
      h: number;
      x: number;
      y: number;
      before: Snapshot;
      moved: boolean;
    };

interface PaletteItem {
  key: string;
  labelKey: string;
  refSize: [number, number];
  sampleSize: [number, number];
  make: () => CanvasLayer["kind"];
}

const PALETTE_ITEMS: PaletteItem[] = [
  {
    key: "ring_full",
    labelKey: "displays.canvas.palette.ringFull",
    refSize: [200, 200],
    sampleSize: [160, 160],
    make: () => ({
      type: "ring",
      source: { sensor: "gpu0:temp", min: 0, max: 100, decimals: 0 },
      style: "full",
      label: "GPU 溫度",
      fill: { type: "gradient", from: "#00e5ff", to: "#3b82f6" },
      track: "#1e293b",
      thickness: 0.16,
      text: { font: "sans", bold: true, color: "#ffffff" },
    }),
  },
  {
    key: "ring_arc",
    labelKey: "displays.canvas.palette.ringArc",
    refSize: [200, 200],
    sampleSize: [160, 160],
    make: () => ({
      type: "ring",
      source: { sensor: "system:cpu.load", min: 0, max: 100, decimals: 0 },
      style: "arc",
      label: "CPU",
      fill: { type: "gradient", from: "#22c55e", to: "#00e5ff" },
      track: "#1e293b",
      thickness: 0.16,
      text: { font: "sans", bold: true, color: "#ffffff" },
    }),
  },
  {
    key: "bar_stacked",
    labelKey: "displays.canvas.palette.barStacked",
    refSize: [360, 60],
    sampleSize: [240, 64],
    make: () => ({
      type: "bar",
      source: { sensor: "system:ram.load", min: 0, max: 100, decimals: 0 },
      style: "stacked",
      label: "RAM",
      fill: { type: "gradient", from: "#38bdf8", to: "#6366f1" },
      track: "#1e293b",
      text: { font: "sans", bold: true, color: "#ffffff" },
    }),
  },
  {
    key: "bar_inline",
    labelKey: "displays.canvas.palette.barInline",
    refSize: [480, 40],
    sampleSize: [280, 44],
    make: () => ({
      type: "bar",
      source: { sensor: "gpu0:temp", min: 0, max: 100, decimals: 0 },
      style: "inline",
      label: "GPU 溫度",
      fill: { type: "solid", color: "#f59e0b" },
      track: "#1e293b",
      text: { font: "sans", bold: true, color: "#ffffff" },
    }),
  },
  {
    key: "ring_minimal",
    labelKey: "displays.canvas.palette.ringMinimal",
    refSize: [200, 200],
    sampleSize: [160, 160],
    make: () => ({
      type: "ring",
      source: { sensor: "gpu0:temp", min: 0, max: 100, decimals: 0 },
      style: "minimal",
      label: "GPU",
      fill: { type: "gradient", from: "#00e5ff", to: "#3b82f6" },
      track: "#1e293b",
      thickness: 0.16,
      text: { font: "sans", bold: true, color: "#ffffff" },
    }),
  },
  {
    key: "ring_card",
    labelKey: "displays.canvas.palette.ringCard",
    refSize: [200, 200],
    sampleSize: [160, 160],
    make: () => ({
      type: "ring",
      source: { sensor: "gpu0:load", min: 0, max: 100, decimals: 0 },
      style: "full",
      label: "GPU",
      fill: { type: "gradient", from: "#00e5ff", to: "#3b82f6" },
      track: "#1e293b",
      thickness: 0.16,
      text: { font: "sans", bold: true, color: "#ffffff" },
      card: true,
    }),
  },
  {
    key: "bar_card",
    labelKey: "displays.canvas.palette.barCard",
    refSize: [360, 90],
    sampleSize: [240, 72],
    make: () => ({
      type: "bar",
      source: { sensor: "system:ram.load", min: 0, max: 100, decimals: 0 },
      style: "stacked",
      label: "RAM",
      fill: { type: "gradient", from: "#38bdf8", to: "#6366f1" },
      track: "#1e293b",
      text: { font: "sans", bold: true, color: "#ffffff" },
      card: true,
    }),
  },
  {
    key: "value_card",
    labelKey: "displays.canvas.palette.valueCard",
    refSize: [200, 120],
    sampleSize: [180, 108],
    make: () => ({
      type: "value",
      source: { sensor: "gpu0:power", min: 0, max: 400, decimals: 0 },
      label: "GPU",
      accent: "#f59e0b",
      text: { font: "sans", bold: true, color: "#ffffff" },
      card: true,
    }),
  },
  {
    key: "clock_card",
    labelKey: "displays.canvas.palette.clockCard",
    refSize: [360, 160],
    sampleSize: [240, 110],
    make: () => ({
      type: "clock",
      format: "hh_mm",
      text: { font: "sans", bold: true, color: "#ffffff" },
      card: true,
    }),
  },
  {
    key: "value",
    labelKey: "displays.canvas.palette.value",
    refSize: [200, 120],
    sampleSize: [180, 108],
    make: () => ({
      type: "value",
      source: { sensor: "gpu0:power", min: 0, max: 400, decimals: 0 },
      label: "GPU",
      accent: "#f59e0b",
      text: { font: "sans", bold: true, color: "#ffffff" },
    }),
  },
  {
    key: "clock_hm",
    labelKey: "displays.canvas.palette.clockHm",
    refSize: [360, 120],
    sampleSize: [220, 80],
    make: () => ({
      type: "clock",
      format: "hh_mm",
      text: { font: "mono", bold: true, color: "#ffffff" },
    }),
  },
  {
    key: "clock_hms",
    labelKey: "displays.canvas.palette.clockHms",
    refSize: [360, 120],
    sampleSize: [240, 80],
    make: () => ({
      type: "clock",
      format: "hh_mm_ss",
      text: { font: "mono", bold: true, color: "#ffffff" },
    }),
  },
  {
    key: "date",
    labelKey: "displays.canvas.palette.date",
    refSize: [360, 60],
    sampleSize: [240, 56],
    make: () => ({
      type: "date",
      format: "iso",
      text: { font: "sans", bold: false, color: "#cbd5e1" },
    }),
  },
  {
    key: "text",
    labelKey: "displays.canvas.palette.text",
    refSize: [220, 60],
    sampleSize: [200, 64],
    make: () => ({
      type: "text",
      text: "ZeroRGB",
      font_size: 28,
      color: "#ffffff",
      align: "center",
    }),
  },
  {
    key: "sensor",
    labelKey: "displays.canvas.palette.sensor",
    refSize: [200, 60],
    sampleSize: [200, 64],
    make: () => ({
      type: "sensor",
      sensor: "gpu0:temp",
      format: "{value}{unit}",
      unit: null,
      font_size: 28,
      color: "#00e5ff",
      align: "center",
    }),
  },
  {
    key: "image",
    labelKey: "displays.canvas.palette.image",
    refSize: [160, 160],
    sampleSize: [160, 160],
    make: () => ({ type: "image", path: "", fit: "cover" }),
  },
];

const sampleThumbCache = new Map<string, string>();

function newLayerId(): string {
  return `l_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 6)}`;
}

function layerSummary(layer: CanvasLayer, t: (k: string) => string): string {
  const k = layer.kind;
  if (k.type === "image") return k.path ? mediaFileName(k.path) : t("displays.canvas.emptyImage");
  if (k.type === "text") return k.text || t("displays.canvas.emptyText");
  if (k.type === "sensor") return k.sensor || t("displays.canvas.emptySensor");
  if (k.type === "ring" || k.type === "bar" || k.type === "value") return k.label || k.source.sensor;
  if (k.type === "clock") return k.format === "hh_mm_ss" ? "HH:MM:SS" : "HH:MM";
  if (k.type === "html") return k.widget || "HTML";
  return t("displays.canvas.palette.date");
}

function isUserWidget(item: HtmlWidgetSummary): boolean {
  return item.installed && item.source !== "store";
}

function LayerKindIcon({ type }: { type: CanvasLayer["kind"]["type"] }) {
  if (type === "image") return <ImageIcon className="size-3.5 shrink-0" />;
  if (type === "text") return <Type className="size-3.5 shrink-0" />;
  if (type === "ring") return <Gauge className="size-3.5 shrink-0" />;
  if (type === "clock" || type === "date") return <Clock className="size-3.5 shrink-0" />;
  if (type === "html") return <Code2 className="size-3.5 shrink-0" />;
  return <Activity className="size-3.5 shrink-0" />;
}

function placeMarginBadge({
  axis,
  from,
  to,
  cross,
  scale,
  otherBoxes,
  screenW,
  screenH,
  round,
}: {
  axis: "x" | "y";
  from: number;
  to: number;
  cross: number;
  scale: number;
  otherBoxes: RotatedBounds[];
  screenW: number;
  screenH: number;
  round: boolean;
}): { leftPx: number; topPx: number } {
  const s = Math.max(0.15, scale);
  const bw = 34 / s;
  const bh = 14 / s;
  const pad = 2 / s;
  const offset = 11 / s;
  const mid = (from + to) / 2;

  const overlapsOther = (cx: number, cy: number) =>
    otherBoxes.some(
      (b) =>
        cx + bw / 2 + pad > b.minX &&
        cx - bw / 2 - pad < b.maxX &&
        cy + bh / 2 + pad > b.minY &&
        cy - bh / 2 - pad < b.maxY,
    );

  const insideScreen = (cx: number, cy: number) => {
    const x = cx - bw / 2;
    const y = cy - bh / 2;
    if (x < 1 || y < 1 || x + bw > screenW - 1 || y + bh > screenH - 1) return false;
    return !round || isRectInsideCircle(x, y, bw, bh, screenW, screenH, 0);
  };

  const span = Math.max(0, to - from);
  const candidates: { cx: number; cy: number }[] = [];
  if (axis === "x") {
    const xs =
      span >= bw
        ? [mid, from + bw / 2 + pad, to - bw / 2 - pad, from + span * 0.25, from + span * 0.75]
        : [mid, Math.max(bw / 2 + pad, from), Math.min(screenW - bw / 2 - pad, to)];
    for (const cy of [cross - offset, cross + offset]) {
      for (const cx of xs) candidates.push({ cx, cy });
    }
  } else {
    const ys =
      span >= bh
        ? [mid, to - bh / 2 - pad, from + bh / 2 + pad, from + span * 0.75, from + span * 0.25]
        : [mid, Math.max(bh / 2 + pad, from), Math.min(screenH - bh / 2 - pad, to)];
    for (const cx of [cross + bw / 2 + 6 / s, cross - bw / 2 - 6 / s]) {
      for (const cy of ys) candidates.push({ cx, cy });
    }
  }

  const chosen =
    candidates.find((c) => !overlapsOther(c.cx, c.cy) && insideScreen(c.cx, c.cy)) ??
    candidates.find((c) => !overlapsOther(c.cx, c.cy)) ??
    candidates[0];

  const clampedX = Math.max(bw / 2 + 1, Math.min(screenW - bw / 2 - 1, chosen.cx));
  const clampedY = Math.max(bh / 2 + 1, Math.min(screenH - bh / 2 - 1, chosen.cy));
  return { leftPx: clampedX * scale, topPx: clampedY * scale };
}

function EdgeMarginSegmentView({
  axis,
  from,
  to,
  cross,
  margin,
  snapped,
  scale,
  otherBoxes,
  screenW,
  screenH,
  round,
}: {
  axis: "x" | "y";
  from: number;
  to: number;
  cross: number;
  margin: number;
  snapped: boolean;
  scale: number;
  otherBoxes: RotatedBounds[];
  screenW: number;
  screenH: number;
  round: boolean;
}) {
  if (margin <= 0) return null;
  const spanPx = Math.max(1, (to - from) * scale);
  const lineClass = snapped ? "bg-amber-400/95" : "bg-sky-400/65";
  const tickClass = snapped ? "border-amber-400/95" : "border-sky-400/65";
  const badgeClass = snapped
    ? "border border-amber-400/60 bg-popover/95 text-amber-300"
    : "border border-border bg-popover/90 text-muted-foreground";
  const badgePos = placeMarginBadge({ axis, from, to, cross, scale, otherBoxes, screenW, screenH, round });
  return (
    <>
      {axis === "x" ? (
        <div
          className={cn("pointer-events-none absolute flex items-center border-x", tickClass)}
          style={{ left: from * scale, width: spanPx, top: cross * scale - 4, height: 8 }}
        >
          <span className={cn("h-px w-full", lineClass)} />
        </div>
      ) : (
        <div
          className={cn("pointer-events-none absolute flex justify-center border-y", tickClass)}
          style={{ top: from * scale, height: spanPx, left: cross * scale - 4, width: 8 }}
        >
          <span className={cn("h-full w-px", lineClass)} />
        </div>
      )}
      <span
        className={cn(
          "pointer-events-none absolute -translate-x-1/2 -translate-y-1/2 rounded px-1 font-mono text-[9px] leading-tight whitespace-nowrap",
          badgeClass,
        )}
        style={{ left: badgePos.leftPx, top: badgePos.topPx }}
      >
        {margin}px
      </span>
    </>
  );
}

function WidgetCardTile({
  label,
  disabled,
  onClick,
  preview,
  badge,
  menu,
}: {
  label: string;
  disabled?: boolean;
  onClick: () => void;
  preview: ReactNode;
  badge?: ReactNode;
  menu: ReactNode;
}) {
  return (
    <ContextMenu>
      <ContextMenuTrigger
        render={
          <button
            type="button"
            aria-label={label}
            disabled={disabled}
            onClick={onClick}
            className="group relative flex w-full min-w-0 flex-col items-center gap-1 rounded-md border border-border bg-card/60 p-1 text-center transition-colors outline-none hover:border-border-subtle hover:bg-accent/60 focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:ring-inset active:bg-accent disabled:pointer-events-none disabled:opacity-40"
          />
        }
      >
        <div className="relative flex h-10 w-full items-center justify-center overflow-hidden rounded bg-[#0b0d12]">
          {preview}
          {badge}
        </div>
        <span className="w-full truncate text-xs leading-tight font-medium text-text-secondary transition-colors group-hover:text-foreground">
          {label}
        </span>
      </ContextMenuTrigger>
      <ContextMenuContent>{menu}</ContextMenuContent>
    </ContextMenu>
  );
}

function WidgetPaletteCard({ item, disabled, onAdd }: { item: PaletteItem; disabled?: boolean; onAdd: () => void }) {
  const { t } = useTranslation();
  const dpr = typeof window !== "undefined" ? Math.min(3, Math.max(1, window.devicePixelRatio || 1)) : 1;
  const sw = Math.round(item.sampleSize[0] * dpr);
  const sh = Math.round(item.sampleSize[1] * dpr);
  const cacheKey = `${item.key}:${sw}x${sh}`;
  const [thumb, setThumb] = useState<string | undefined>(() => sampleThumbCache.get(cacheKey));

  useEffect(() => {
    if (thumb || item.key === "image") return;
    let dead = false;
    previewWidgetSample(
      { id: item.key, kind: item.make(), x: 0, y: 0, w: sw, h: sh, rotation: 0, opacity: 1, visible: true },
      sw,
      sh,
    )
      .then((url) => {
        sampleThumbCache.set(cacheKey, url);
        if (!dead) setThumb(url);
      })
      .catch(() => {});
    return () => {
      dead = true;
    };
  }, [item, thumb, sw, sh, cacheKey]);

  return (
    <WidgetCardTile
      label={t(item.labelKey)}
      disabled={disabled}
      onClick={onAdd}
      preview={
        thumb ? (
          <img src={thumb} alt="" className="max-h-full max-w-full object-contain" />
        ) : (
          <LayerKindIcon type={item.make().type} />
        )
      }
      menu={
        <ContextMenuItem disabled={disabled} onClick={onAdd}>
          <Plus />
          {t("displays.canvas.addToDesign")}
        </ContextMenuItem>
      }
    />
  );
}

export function CanvasEditor({
  info,
  rotation,
  deviceId,
  displayId,
  backgroundColor,
  background,
  layers,
  disabled,
  sameSizeCount,
  stageFooter,
  onApply,
  onApplySameSize,
}: CanvasEditorProps) {
  const { t } = useTranslation();
  const sensors = useSensors();
  const size = effectiveSize(info, rotation);
  const round = info.shape === "circle";

  const [designName, setDesignName] = useState(() => t("displays.canvas.untitledDesign"));
  const [localBg, setLocalBg] = useState<Rgb>(backgroundColor);
  const [localImage, setLocalImage] = useState<string | null>(background);
  const [localLayers, setLocalLayers] = useState<CanvasLayer[]>(layers);
  const [selectedId, setSelectedId] = useState<string | null>(() => layers.at(-1)?.id ?? null);
  const [flashLayerId, setFlashLayerId] = useState<string | null>(null);
  const [leftTab, setLeftTab] = useState<"widgets" | "layers">("widgets");
  const [widgetQuery, setWidgetQuery] = useState("");
  const [widgetFilter, setWidgetFilter] = useState<"all" | "mine" | "builtin">("all");
  const [showDesigns, setShowDesigns] = useState(false);
  const [templates, setTemplates] = useState<DesignTemplate[]>([]);
  const [htmlWidgets, setHtmlWidgets] = useState<HtmlWidgetSummary[]>([]);
  const [editingWidgetId, setEditingWidgetId] = useState<string | null>(null);
  const [promptedEngine, setPromptedEngine] = useState(false);
  const [showEngineDialog, setShowEngineDialog] = useState(false);
  const [savedDesigns, setSavedDesigns] = useState<SavedCanvasSummary[]>([]);
  const [dragReorderId, setDragReorderId] = useState<string | null>(null);
  const [snapGuides, setSnapGuides] = useState<{
    xGuides: number[];
    yGuides: number[];
    spacingGuides: SpacingGuide[];
    edgeMargins: EdgeMarginGuide[];
  }>({ xGuides: [], yGuides: [], spacingGuides: [], edgeMargins: [] });

  const [history, setHistory] = useState<Snapshot[]>([]);
  const [future, setFuture] = useState<Snapshot[]>([]);

  const [backendFrame, setBackendFrame] = useState<string | undefined>();
  const stageAreaRef = useRef<HTMLDivElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const layerItemRefs = useRef<Record<string, HTMLDivElement | null>>({});
  const [stageAreaSize, setStageAreaSize] = useState({ w: 300, h: 224 });
  const [stageWidth, setStageWidth] = useState(300);
  const dragRef = useRef<DragState | null>(null);
  const { defaultLayout, onLayoutChanged } = useDefaultLayout({
    id: "zerorgb:canvas-editor-split",
    storage: localStorage,
  });

  const commitSnapshot = useCallback((snap: Snapshot) => {
    setHistory((h) => [
      ...h.slice(-(MAX_HISTORY - 1)),
      { bg: snap.bg, image: snap.image, layers: structuredClone(snap.layers) },
    ]);
    setFuture([]);
  }, []);

  const refreshSaved = useCallback(() => {
    listCanvases()
      .then(setSavedDesigns)
      .catch(() => {});
  }, []);

  useEffect(() => {
    refreshSaved();
  }, [refreshSaved]);

  useEffect(() => {
    const el = stageAreaRef.current;
    if (!el) return;
    const updateArea = () => {
      if (el.clientWidth > 0 && el.clientHeight > 0) {
        setStageAreaSize({ w: el.clientWidth, h: el.clientHeight });
      }
    };
    updateArea();
    const ro = new ResizeObserver(updateArea);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const fitScale = Math.min(
    Math.max(1, stageAreaSize.w - 2) / Math.max(1, size.width),
    Math.max(1, stageAreaSize.h - 2) / Math.max(1, size.height),
  );
  const stageBoxW = Math.max(1, Math.floor(size.width * fitScale));
  const stageBoxH = Math.max(1, Math.floor(size.height * fitScale));

  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const updateWidth = () => {
      if (el.clientWidth > 0) setStageWidth(el.clientWidth);
    };
    updateWidth();
    const ro = new ResizeObserver(updateWidth);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const scale = stageWidth / Math.max(1, size.width);

  const dirty = useMemo(
    () =>
      localBg !== backgroundColor ||
      localImage !== background ||
      JSON.stringify(localLayers) !== JSON.stringify(layers),
    [localBg, localImage, localLayers, backgroundColor, background, layers],
  );

  const refreshStagePreview = useCallback(() => {
    if (!deviceId || !displayId) return;
    const dpr = typeof window !== "undefined" ? Math.min(3, Math.max(1, window.devicePixelRatio || 1)) : 1;
    const displayedHeight = (stageWidth * size.height) / Math.max(1, size.width);
    const maxEdge = Math.max(64, Math.round(Math.max(stageWidth, displayedHeight) * dpr));
    displayPreview(
      deviceId,
      displayId,
      "",
      "cover",
      rotation,
      {
        mode: "canvas",
        background_color: localBg,
        ...(localImage ? { background: localImage } : {}),
        layers: localLayers,
      },
      maxEdge,
    )
      .then((url) => setBackendFrame(url))
      .catch(() => {});
  }, [deviceId, displayId, rotation, localBg, localImage, localLayers, stageWidth, size.width, size.height]);

  useEffect(() => {
    if (!deviceId || !displayId) return;
    const timer = setTimeout(() => {
      refreshStagePreview();
    }, 150);
    return () => clearTimeout(timer);
  }, [deviceId, displayId, refreshStagePreview]);

  const selectedLayer = useMemo(() => localLayers.find((l) => l.id === selectedId) ?? null, [localLayers, selectedId]);

  const setScene = useCallback(
    (nextBg: Rgb, nextLayers: CanvasLayer[], nextImage: string | null = localImage, record = true) => {
      if (record) commitSnapshot({ bg: localBg, image: localImage, layers: localLayers });
      setLocalBg(nextBg);
      setLocalImage(nextImage);
      setLocalLayers(nextLayers);
    },
    [commitSnapshot, localBg, localImage, localLayers],
  );

  const reloadWidgets = useCallback(() => {
    listHtmlWidgets()
      .then(setHtmlWidgets)
      .catch(() => {});
  }, []);

  const reloadTemplates = useCallback(() => {
    void listDesignTemplates().then(setTemplates);
  }, []);

  const engine = useHtmlEngine(() => {
    reloadWidgets();
    refreshStagePreview();
  });

  const maybePromptEngine = useCallback(() => {
    if (engine.status && !engine.status.installed && !promptedEngine) {
      setPromptedEngine(true);
      setShowEngineDialog(true);
    }
  }, [engine.status, promptedEngine]);

  useEffect(() => {
    reloadWidgets();
  }, [reloadWidgets]);

  useEffect(() => {
    if (showDesigns) {
      reloadTemplates();
      refreshSaved();
    }
  }, [showDesigns, reloadTemplates, refreshSaved]);

  // Keep flash highlight brief and scroll layer row into view when selected
  useEffect(() => {
    if (!flashLayerId) return;
    const timer = setTimeout(() => setFlashLayerId(null), 950);
    return () => clearTimeout(timer);
  }, [flashLayerId]);

  useEffect(() => {
    if (leftTab === "layers" && selectedId) {
      layerItemRefs.current[selectedId]?.scrollIntoView({ block: "nearest", behavior: "smooth" });
    }
  }, [leftTab, selectedId]);

  const undo = useCallback(() => {
    const prev = history.at(-1);
    if (!prev) return;
    setHistory((h) => h.slice(0, -1));
    setFuture((f) => [...f, { bg: localBg, image: localImage, layers: structuredClone(localLayers) }]);
    setLocalBg(prev.bg);
    setLocalImage(prev.image);
    setLocalLayers(prev.layers);
    setSelectedId((cur) => (prev.layers.some((l) => l.id === cur) ? cur : (prev.layers.at(-1)?.id ?? null)));
  }, [history, localBg, localImage, localLayers]);

  const redo = useCallback(() => {
    const next = future.at(-1);
    if (!next) return;
    setFuture((f) => f.slice(0, -1));
    setHistory((h) => [...h, { bg: localBg, image: localImage, layers: structuredClone(localLayers) }]);
    setLocalBg(next.bg);
    setLocalImage(next.image);
    setLocalLayers(next.layers);
    setSelectedId((cur) => (next.layers.some((l) => l.id === cur) ? cur : (next.layers.at(-1)?.id ?? null)));
  }, [future, localBg, localImage, localLayers]);

  const undoRef = useRef(undo);
  useEffect(() => {
    undoRef.current = undo;
  }, [undo]);

  const announceAdded = useCallback(
    (layer: CanvasLayer, displayLabel: string) => {
      setSelectedId(layer.id);
      setFlashLayerId(layer.id);
      stageRef.current?.scrollIntoView({ block: "nearest", behavior: "smooth" });
      notify.action(t("displays.canvas.addedToast", { name: displayLabel }), t("displays.canvas.undo"), () => {
        undoRef.current();
      });
    },
    [t],
  );

  /** Add an HTML widget at its default size (shrunk to fit the screen), placed in free space without overlap. */
  const insertHtmlWidget = (item: HtmlWidgetSummary) => {
    if (disabled || localLayers.length >= CANVAS_MAX_LAYERS) return;
    maybePromptEngine();
    const defaults: Record<string, ParamValue> = {};
    for (const p of item.manifest.params ?? []) defaults[p.key] = p.default;
    const dw = item.manifest.default_size?.w ?? 360;
    const dh = item.manifest.default_size?.h ?? 360;
    const fit = Math.min(1, (size.width * 0.9) / Math.max(1, dw), (size.height * 0.9) / Math.max(1, dh));
    const w = Math.max(MIN_LAYER_SIZE, Math.round(dw * fit));
    const h = Math.max(MIN_LAYER_SIZE, Math.round(dh * fit));
    const visibleExisting = localLayers.filter((l) => l.visible !== false);
    const placed = findNonOverlappingPosition(w, h, visibleExisting, size.width, size.height, { round });
    const next: CanvasLayer = {
      id: newLayerId(),
      kind: { type: "html", widget: item.manifest.id, version: item.manifest.version ?? null, params: defaults },
      ...placed,
      rotation: 0,
      opacity: 1,
      visible: true,
      locked: false,
    };
    setScene(localBg, [...localLayers, next]);
    announceAdded(next, item.manifest.name);
  };

  const addWidget = (item: PaletteItem) => {
    if (disabled || localLayers.length >= CANVAS_MAX_LAYERS) return;
    const [rw, rh] = item.refSize;
    const maxW = size.width * 0.4;
    const maxH = size.height * 0.4;
    const s = Math.min(1, maxW / rw, maxH / rh);
    const w = Math.max(MIN_LAYER_SIZE, Math.round(rw * s));
    const h = Math.max(MIN_LAYER_SIZE, Math.round(rh * s));
    const visibleExisting = localLayers.filter((l) => l.visible !== false);
    const placed = findNonOverlappingPosition(w, h, visibleExisting, size.width, size.height, { round });
    const next: CanvasLayer = {
      id: newLayerId(),
      kind: item.make(),
      ...placed,
      rotation: 0,
      opacity: 1,
      visible: true,
      locked: false,
    };
    setScene(localBg, [...localLayers, next]);
    announceAdded(next, t(item.labelKey));
  };

  const handleNewWidget = async () => {
    maybePromptEngine();
    const id = `widget-${Date.now().toString(36)}`;
    try {
      await createHtmlWidget(id, t("displays.html.newWidgetName"));
      const list = await listHtmlWidgets();
      setHtmlWidgets(list);
      const created = list.find((x) => x.manifest.id === id);
      if (created) insertHtmlWidget(created);
      setEditingWidgetId(id);
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  const duplicateHtmlAsMyWidget = async (item: HtmlWidgetSummary, attachToLayerId?: string) => {
    const copyId = `${item.manifest.id}-${Date.now().toString(36)}`;
    try {
      await createHtmlWidget(copyId, `${item.manifest.name} (${t("displays.html.copy")})`, item.manifest.id);
      if (attachToLayerId) {
        updateLayerKind(attachToLayerId, (k) => (k.type === "html" ? { ...k, widget: copyId, version: null } : k));
      }
      reloadWidgets();
      setEditingWidgetId(copyId);
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  const handleDeleteHtmlWidget = async (item: HtmlWidgetSummary) => {
    if (!isUserWidget(item)) return;
    try {
      await deleteHtmlWidget(item.manifest.id);
      reloadWidgets();
      notify.success(t("displays.html.deleted"));
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  const handleImportWidget = async () => {
    try {
      const file = await open({
        multiple: false,
        directory: false,
        filters: [{ name: "ZIP", extensions: ["zip"] }],
      });
      if (typeof file !== "string") return;
      const manifest = await importHtmlWidget(file);
      reloadWidgets();
      notify.success(t("displays.html.imported", { name: manifest.name }));
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  const handleExportWidget = async (widgetId: string) => {
    try {
      const dest = await saveDialog({
        defaultPath: `${widgetId}.zip`,
        filters: [{ name: "ZIP", extensions: ["zip"] }],
      });
      if (!dest) return;
      await exportHtmlWidget(widgetId, dest);
      notify.success(t("displays.html.exported"));
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  const handleImportDesign = async () => {
    try {
      const file = await open({
        multiple: false,
        directory: false,
        filters: [{ name: "ZIP", extensions: ["zip"] }],
      });
      if (typeof file !== "string") return;
      const res = await importDesignZip(file);
      reloadWidgets();
      const nextTemplates = await listDesignTemplates();
      setTemplates(nextTemplates);
      const tpl = nextTemplates.find((x) => x.id === `design:${res.id}`);
      if (tpl) {
        const inst = instantiateTemplate(tpl, size.width, size.height);
        await saveCanvas({
          id: `d_${Date.now().toString(36)}`,
          name: res.name,
          width: size.width,
          height: size.height,
          round,
          background_color: inst.background_color,
          background: null,
          layers: inst.layers,
          updated_at: Date.now(),
        });
        refreshSaved();
        setDesignName(res.name);
        setScene(inst.background_color, inst.layers, null);
        setSelectedId(inst.layers.at(-1)?.id ?? null);
      }
      notify.success(t("displays.canvas.importedDesign", { name: res.name }));
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  /** Built-in examples are read-only: editing one first makes a copy and points the layer at it. */
  const editWidgetCode = async (layerId: string, widgetId: string) => {
    const found = htmlWidgets.find((x) => x.manifest.id === widgetId);
    if (found && !isUserWidget(found)) {
      await duplicateHtmlAsMyWidget(found, layerId);
      return;
    }
    setEditingWidgetId(widgetId);
  };

  const updateLayer = useCallback(
    (id: string, patch: Partial<CanvasLayer>, record = true) => {
      const next = localLayers.map((l) => (l.id === id ? { ...l, ...patch } : l));
      setScene(localBg, next, localImage, record);
    },
    [localBg, localImage, localLayers, setScene],
  );

  const updateLayerKind = useCallback(
    (id: string, updater: (k: CanvasLayer["kind"]) => CanvasLayer["kind"]) => {
      const next = localLayers.map((l) => (l.id === id ? { ...l, kind: updater(l.kind) } : l));
      setScene(localBg, next);
    },
    [localBg, localLayers, setScene],
  );

  const duplicateLayer = useCallback(
    (id: string) => {
      if (localLayers.length >= CANVAS_MAX_LAYERS) return;
      const src = localLayers.find((l) => l.id === id);
      if (!src) return;
      const offsetX = src.x + 12 + src.w <= size.width ? 12 : -12;
      const offsetY = src.y + 12 + src.h <= size.height ? 12 : -12;
      const clamped = clampLayerToScreen(
        { x: src.x + offsetX, y: src.y + offsetY, w: src.w, h: src.h, rotation: src.rotation ?? 0 },
        size.width,
        size.height,
        MIN_LAYER_SIZE,
        round,
      );
      const copy: CanvasLayer = {
        ...structuredClone(src),
        id: newLayerId(),
        ...clamped,
        locked: false,
      };
      setScene(localBg, [...localLayers, copy]);
      setSelectedId(copy.id);
    },
    [localBg, localLayers, setScene, size.width, size.height, round],
  );

  const deleteLayer = useCallback(
    (id: string) => {
      const next = localLayers.filter((l) => l.id !== id);
      setScene(localBg, next);
      if (selectedId === id) setSelectedId(next.at(-1)?.id ?? null);
    },
    [localBg, localLayers, selectedId, setScene],
  );

  const reorderLayer = useCallback(
    (id: string, op: "forward" | "backward" | "front" | "back") => {
      const idx = localLayers.findIndex((l) => l.id === id);
      if (idx < 0) return;
      const next = [...localLayers];
      const [item] = next.splice(idx, 1);
      if (op === "front") next.push(item);
      else if (op === "back") next.unshift(item);
      else if (op === "forward") next.splice(Math.min(next.length, idx + 1), 0, item);
      else next.splice(Math.max(0, idx - 1), 0, item);
      setScene(localBg, next);
    },
    [localBg, localLayers, setScene],
  );

  const alignLayer = useCallback(
    (id: string, align: ScreenAlign) => {
      const src = localLayers.find((l) => l.id === id);
      if (!src || src.locked) return;
      const nextRect = alignLayerToScreen(
        { x: src.x, y: src.y, w: src.w, h: src.h, rotation: src.rotation ?? 0 },
        align,
        size.width,
        size.height,
        round,
      );
      updateLayer(id, nextRect);
    },
    [localLayers, size.width, size.height, round, updateLayer],
  );

  const pickImageForLayer = async (layerId: string) => {
    try {
      const chosen = await pickCanvasAsset(t("displays.pickTitle"));
      if (chosen) {
        updateLayerKind(layerId, (k) => (k.type === "image" ? { ...k, path: chosen } : k));
      }
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  // Keyboard shortcuts
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const tag = target?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target?.isContentEditable) return;
      const mod = e.ctrlKey || e.metaKey;
      if (mod && e.key.toLowerCase() === "z") {
        e.preventDefault();
        if (e.shiftKey) redo();
        else undo();
        return;
      }
      if (mod && e.key.toLowerCase() === "y") {
        e.preventDefault();
        redo();
        return;
      }
      if (!selectedLayer) return;
      if (mod && e.key.toLowerCase() === "d") {
        e.preventDefault();
        duplicateLayer(selectedLayer.id);
        return;
      }
      if (e.key === "Delete" || e.key === "Backspace") {
        e.preventDefault();
        deleteLayer(selectedLayer.id);
        return;
      }
      if (selectedLayer.locked) return;
      const step = e.shiftKey ? 10 : 1;
      let dx = 0;
      let dy = 0;
      if (e.key === "ArrowLeft") dx = -step;
      else if (e.key === "ArrowRight") dx = step;
      else if (e.key === "ArrowUp") dy = -step;
      else if (e.key === "ArrowDown") dy = step;
      if (dx !== 0 || dy !== 0) {
        e.preventDefault();
        const clamped = clampLayerToScreen(
          {
            x: selectedLayer.x + dx,
            y: selectedLayer.y + dy,
            w: selectedLayer.w,
            h: selectedLayer.h,
            rotation: selectedLayer.rotation ?? 0,
          },
          size.width,
          size.height,
          MIN_LAYER_SIZE,
          round,
        );
        updateLayer(selectedLayer.id, { x: clamped.x, y: clamped.y });
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [selectedLayer, undo, redo, duplicateLayer, deleteLayer, updateLayer, size.width, size.height, round]);

  // Pointer move / resize / rotate with snapping and bounds clamping
  useEffect(() => {
    const snapThreshold = Math.max(4, Math.round(6 / Math.max(0.15, scale)));
    const onPointerMove = (e: PointerEvent) => {
      const d = dragRef.current;
      if (!d) return;
      const others = localLayers.filter((l) => l.id !== d.id && l.visible !== false);

      if (d.kind === "move") {
        const dx = (e.clientX - d.startX) / scale;
        const dy = (e.clientY - d.startY) / scale;
        if (Math.abs(dx) > 0.5 || Math.abs(dy) > 0.5) d.moved = true;
        const snapped = computeMoveSnap(
          { x: d.origX + dx, y: d.origY + dy, w: d.w, h: d.h, rotation: d.rotation },
          others,
          size.width,
          size.height,
          snapThreshold,
          e.altKey,
          round,
        );
        setSnapGuides({
          xGuides: snapped.xGuides,
          yGuides: snapped.yGuides,
          spacingGuides: snapped.spacingGuides,
          edgeMargins: snapped.edgeMargins,
        });
        setLocalLayers((prev) => prev.map((l) => (l.id === d.id ? { ...l, x: snapped.x, y: snapped.y } : l)));
      } else if (d.kind === "resize") {
        const dx = (e.clientX - d.startX) / scale;
        const dy = (e.clientY - d.startY) / scale;
        if (Math.abs(dx) > 0.5 || Math.abs(dy) > 0.5) d.moved = true;
        const resized = computeResizeSnap(
          { x: d.origX, y: d.origY, w: d.origW, h: d.origH, rotation: d.rotation },
          d.handle,
          dx,
          dy,
          others,
          size.width,
          size.height,
          snapThreshold,
          { keepAspect: e.shiftKey, disableSnap: e.altKey, round },
        );
        setSnapGuides({
          xGuides: resized.xGuides,
          yGuides: resized.yGuides,
          spacingGuides: [],
          edgeMargins: resized.edgeMargins,
        });
        setLocalLayers((prev) =>
          prev.map((l) => (l.id === d.id ? { ...l, x: resized.x, y: resized.y, w: resized.w, h: resized.h } : l)),
        );
      } else if (d.kind === "rotate") {
        d.moved = true;
        const rad = Math.atan2(e.clientY - d.centerY, e.clientX - d.centerX);
        const deg = (rad * 180) / Math.PI + 90;
        const nextRot = snapRotation(deg, e.shiftKey);
        const clamped = clampLayerToScreen(
          { x: d.x, y: d.y, w: d.w, h: d.h, rotation: nextRot },
          size.width,
          size.height,
          MIN_LAYER_SIZE,
          round,
        );
        setLocalLayers((prev) => prev.map((l) => (l.id === d.id ? { ...l, ...clamped, rotation: nextRot } : l)));
      }
    };

    const onPointerUp = () => {
      const d = dragRef.current;
      if (!d) return;
      if (d.moved) {
        commitSnapshot(d.before);
      }
      dragRef.current = null;
      setSnapGuides({ xGuides: [], yGuides: [], spacingGuides: [], edgeMargins: [] });
    };

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
    };
  }, [scale, size.width, size.height, round, localLayers, commitSnapshot]);

  const handleSaveDesign = async () => {
    try {
      const id = `d_${Date.now().toString(36)}`;
      await saveCanvas({
        id,
        name: designName.trim() || t("displays.canvas.untitledDesign"),
        width: size.width,
        height: size.height,
        round,
        background_color: localBg,
        background: localImage,
        layers: localLayers,
        updated_at: Date.now(),
      });
      refreshSaved();
      notify.success(t("displays.canvas.savedNotice"));
    } catch (e) {
      notify.error(String(e));
    }
  };

  const templateName = (tpl: DesignTemplate) =>
    tpl.nameKey ? t(tpl.nameKey, { defaultValue: tpl.name ?? tpl.id }) : (tpl.name ?? tpl.id);

  const pickBackgroundImage = async () => {
    try {
      const chosen = await pickCanvasAsset(
        t("displays.pickTitle"),
        info.layers?.h264 ? [...DISPLAY_EXTENSIONS, ...VIDEO_EXTENSIONS] : DISPLAY_EXTENSIONS,
      );
      if (chosen) setScene(localBg, localLayers, chosen);
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  const queryNorm = widgetQuery.trim().toLowerCase();
  const hasUserWidgets = useMemo(() => htmlWidgets.some(isUserWidget), [htmlWidgets]);
  const myHtmlWidgets = useMemo(
    () =>
      htmlWidgets.filter(
        (w) =>
          isUserWidget(w) &&
          (!queryNorm ||
            w.manifest.name.toLowerCase().includes(queryNorm) ||
            w.manifest.id.toLowerCase().includes(queryNorm)),
      ),
    [htmlWidgets, queryNorm],
  );
  const otherHtmlWidgets = useMemo(
    () =>
      htmlWidgets.filter(
        (w) =>
          !isUserWidget(w) &&
          (!queryNorm ||
            w.manifest.name.toLowerCase().includes(queryNorm) ||
            w.manifest.id.toLowerCase().includes(queryNorm)),
      ),
    [htmlWidgets, queryNorm],
  );
  const filteredBuiltins = useMemo(
    () => PALETTE_ITEMS.filter((item) => !queryNorm || t(item.labelKey).toLowerCase().includes(queryNorm)),
    [queryNorm, t],
  );

  const renderHtmlCard = (item: HtmlWidgetSummary) => {
    const mine = isUserWidget(item);
    return (
      <WidgetCardTile
        key={item.manifest.id}
        label={item.manifest.name}
        disabled={disabled || localLayers.length >= CANVAS_MAX_LAYERS}
        onClick={() => insertHtmlWidget(item)}
        preview={
          item.thumbnail_data_url ? (
            <img src={item.thumbnail_data_url} alt="" className="max-h-full max-w-full object-contain" />
          ) : (
            <Code2 className="size-4 text-muted-foreground" />
          )
        }
        badge={
          mine ? (
            <span className="pointer-events-none absolute top-1 right-1 rounded bg-background/85 p-0.5 text-muted-foreground">
              <Code2 className="size-3" />
            </span>
          ) : null
        }
        menu={
          <>
            <ContextMenuItem
              disabled={disabled || localLayers.length >= CANVAS_MAX_LAYERS}
              onClick={() => insertHtmlWidget(item)}
            >
              <Plus />
              {t("displays.canvas.addToDesign")}
            </ContextMenuItem>
            {mine ? (
              <ContextMenuItem onClick={() => setEditingWidgetId(item.manifest.id)}>
                <Code2 />
                {t("displays.html.editCode")}
              </ContextMenuItem>
            ) : null}
            <ContextMenuItem onClick={() => void duplicateHtmlAsMyWidget(item)}>
              <Copy />
              {t("displays.html.duplicateAsMine")}
            </ContextMenuItem>
            <ContextMenuItem onClick={() => void handleExportWidget(item.manifest.id)}>
              <Download />
              {t("displays.html.exportZip")}
            </ContextMenuItem>
            {mine && (
              <>
                <ContextMenuSeparator />
                <ContextMenuItem variant="destructive" onClick={() => void handleDeleteHtmlWidget(item)}>
                  <Trash2 />
                  {t("displays.canvas.delete")}
                </ContextMenuItem>
              </>
            )}
          </>
        }
      />
    );
  };

  const renderLayerContextMenuContent = (layer: CanvasLayer) => {
    const visible = layer.visible !== false;
    const locked = Boolean(layer.locked);
    return (
      <ContextMenuContent>
        {layer.kind.type === "html" && (
          <>
            <ContextMenuItem
              onClick={() => {
                if (layer.kind.type === "html") void editWidgetCode(layer.id, layer.kind.widget);
              }}
            >
              <Code2 />
              {t("displays.html.editCode")}
            </ContextMenuItem>
            <ContextMenuSeparator />
          </>
        )}
        {layer.kind.type === "image" && (
          <>
            <ContextMenuItem onClick={() => void pickImageForLayer(layer.id)}>
              <ImageIcon />
              {t("displays.chooseFile")}
            </ContextMenuItem>
            <ContextMenuSeparator />
          </>
        )}
        <ContextMenuItem disabled={localLayers.length >= CANVAS_MAX_LAYERS} onClick={() => duplicateLayer(layer.id)}>
          <Copy />
          {t("displays.canvas.duplicate")}
          <ContextMenuShortcut>Ctrl+D</ContextMenuShortcut>
        </ContextMenuItem>
        <ContextMenuItem variant="destructive" onClick={() => deleteLayer(layer.id)}>
          <Trash2 />
          {t("displays.canvas.delete")}
          <ContextMenuShortcut>Del</ContextMenuShortcut>
        </ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuSub>
          <ContextMenuSubTrigger>
            <Layers />
            {t("displays.canvas.orderMenu")}
          </ContextMenuSubTrigger>
          <ContextMenuSubContent>
            <ContextMenuItem onClick={() => reorderLayer(layer.id, "front")}>
              <ArrowUpToLine />
              {t("displays.canvas.toFront")}
            </ContextMenuItem>
            <ContextMenuItem onClick={() => reorderLayer(layer.id, "forward")}>
              <ArrowUp />
              {t("displays.canvas.bringForward")}
            </ContextMenuItem>
            <ContextMenuItem onClick={() => reorderLayer(layer.id, "backward")}>
              <ArrowDown />
              {t("displays.canvas.sendBackward")}
            </ContextMenuItem>
            <ContextMenuItem onClick={() => reorderLayer(layer.id, "back")}>
              <ArrowDownToLine />
              {t("displays.canvas.toBack")}
            </ContextMenuItem>
          </ContextMenuSubContent>
        </ContextMenuSub>
        <ContextMenuSub>
          <ContextMenuSubTrigger disabled={locked}>
            <AlignCenterHorizontal />
            {t("displays.canvas.alignMenu")}
          </ContextMenuSubTrigger>
          <ContextMenuSubContent>
            <ContextMenuItem disabled={locked} onClick={() => alignLayer(layer.id, "left")}>
              <AlignStartVertical />
              {t("displays.canvas.alignLeft")}
            </ContextMenuItem>
            <ContextMenuItem disabled={locked} onClick={() => alignLayer(layer.id, "center")}>
              <AlignCenterVertical />
              {t("displays.canvas.alignCenter")}
            </ContextMenuItem>
            <ContextMenuItem disabled={locked} onClick={() => alignLayer(layer.id, "right")}>
              <AlignEndVertical />
              {t("displays.canvas.alignRight")}
            </ContextMenuItem>
            <ContextMenuSeparator />
            <ContextMenuItem disabled={locked} onClick={() => alignLayer(layer.id, "top")}>
              <AlignStartHorizontal />
              {t("displays.canvas.alignTop")}
            </ContextMenuItem>
            <ContextMenuItem disabled={locked} onClick={() => alignLayer(layer.id, "middle")}>
              <AlignCenterHorizontal />
              {t("displays.canvas.alignMiddle")}
            </ContextMenuItem>
            <ContextMenuItem disabled={locked} onClick={() => alignLayer(layer.id, "bottom")}>
              <AlignEndHorizontal />
              {t("displays.canvas.alignBottom")}
            </ContextMenuItem>
            <ContextMenuSeparator />
            <ContextMenuItem disabled={locked} onClick={() => alignLayer(layer.id, "equalMargins")}>
              <Focus />
              {t("displays.canvas.alignEqualMargins")}
            </ContextMenuItem>
          </ContextMenuSubContent>
        </ContextMenuSub>
        <ContextMenuSeparator />
        <ContextMenuItem onClick={() => updateLayer(layer.id, { locked: !locked })}>
          {locked ? <Unlock /> : <Lock />}
          {locked ? t("displays.canvas.unlock") : t("displays.canvas.lock")}
        </ContextMenuItem>
        <ContextMenuItem onClick={() => updateLayer(layer.id, { visible: !visible })}>
          {visible ? <EyeOff /> : <Eye />}
          {visible ? t("displays.canvas.hide") : t("displays.canvas.show")}
        </ContextMenuItem>
      </ContextMenuContent>
    );
  };

  const stageElement = (
    <div className="flex min-h-0 w-full flex-1 items-center justify-center overflow-hidden rounded-lg bg-[#0F0F11] p-2">
      <div ref={stageAreaRef} className="flex size-full min-h-0 items-center justify-center">
        <div
          ref={stageRef}
          onPointerDown={() => setSelectedId(null)}
          className={cn(
            "relative box-content select-none overflow-hidden border border-border-subtle",
            !round && "rounded-lg",
          )}
          style={{
            width: stageBoxW,
            height: stageBoxH,
            borderRadius: round ? "50%" : undefined,
            backgroundColor: localBg,
          }}
        >
          {backendFrame && (
            <img
              src={backendFrame}
              alt={t("displays.preview")}
              draggable={false}
              className="pointer-events-none size-full object-fill"
            />
          )}

          {localLayers.map((layer) => {
            if (layer.visible === false) return null;
            const isSelected = layer.id === selectedId;
            const isFlashing = layer.id === flashLayerId;
            const locked = Boolean(layer.locked);
            const rot = layer.rotation ?? 0;
            return (
              <ContextMenu key={layer.id}>
                <ContextMenuTrigger
                  render={
                    <div
                      onPointerDown={(e) => {
                        if (disabled || e.button !== 0) return;
                        e.stopPropagation();
                        setSelectedId(layer.id);
                        if (locked) return;
                        dragRef.current = {
                          kind: "move",
                          id: layer.id,
                          startX: e.clientX,
                          startY: e.clientY,
                          origX: layer.x,
                          origY: layer.y,
                          w: layer.w,
                          h: layer.h,
                          rotation: rot,
                          before: { bg: localBg, image: localImage, layers: structuredClone(localLayers) },
                          moved: false,
                        };
                      }}
                      onDoubleClick={(e) => {
                        if (disabled) return;
                        e.stopPropagation();
                        if (layer.kind.type === "html") {
                          void editWidgetCode(layer.id, layer.kind.widget);
                        } else if (layer.kind.type === "image") {
                          void pickImageForLayer(layer.id);
                        }
                      }}
                      className={cn(
                        "absolute",
                        locked ? "cursor-default" : "cursor-move",
                        isFlashing
                          ? "ring-2 ring-sky-400"
                          : isSelected
                            ? "ring-1 ring-cyan-400"
                            : "hover:ring-1 hover:ring-white/30",
                      )}
                      style={{
                        left: layer.x * scale,
                        top: layer.y * scale,
                        width: layer.w * scale,
                        height: layer.h * scale,
                        transform: rot ? `rotate(${rot}deg)` : undefined,
                        transformOrigin: "center center",
                      }}
                    />
                  }
                >
                  {isSelected && locked && (
                    <span className="pointer-events-none absolute top-1 right-1 rounded bg-background/85 p-0.5 text-muted-foreground">
                      <Lock className="size-2.5" />
                    </span>
                  )}
                  {isSelected && !locked && (
                    <>
                      {/* Rotation handle above top-center */}
                      <div
                        title={t("displays.canvas.rotationSnapHint")}
                        onPointerDown={(e) => {
                          if (disabled || e.button !== 0) return;
                          e.stopPropagation();
                          const stageRect = stageRef.current?.getBoundingClientRect();
                          if (!stageRect) return;
                          const centerX = stageRect.left + (layer.x + layer.w / 2) * scale;
                          const centerY = stageRect.top + (layer.y + layer.h / 2) * scale;
                          dragRef.current = {
                            kind: "rotate",
                            id: layer.id,
                            centerX,
                            centerY,
                            x: layer.x,
                            y: layer.y,
                            w: layer.w,
                            h: layer.h,
                            before: { bg: localBg, image: localImage, layers: structuredClone(localLayers) },
                            moved: false,
                          };
                        }}
                        className="absolute -top-5 left-1/2 flex size-3.5 -translate-x-1/2 cursor-grab items-center justify-center rounded-full border border-cyan-400 bg-background text-cyan-400"
                      >
                        <RotateCw className="size-2" />
                      </div>
                      {HANDLES.map((handle) => (
                        <div
                          key={handle}
                          onPointerDown={(e) => {
                            if (disabled || e.button !== 0) return;
                            e.stopPropagation();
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
                              rotation: rot,
                              before: { bg: localBg, image: localImage, layers: structuredClone(localLayers) },
                              moved: false,
                            };
                          }}
                          className={cn(
                            "absolute size-2.5 rounded-xs border border-cyan-400 bg-background",
                            handle === "nw" && "-left-1 -top-1 cursor-nwse-resize",
                            handle === "n" && "-top-1 left-1/2 -translate-x-1/2 cursor-ns-resize",
                            handle === "ne" && "-right-1 -top-1 cursor-nesw-resize",
                            handle === "e" && "-right-1 top-1/2 -translate-y-1/2 cursor-ew-resize",
                            handle === "se" && "-bottom-1 -right-1 cursor-nwse-resize",
                            handle === "s" && "-bottom-1 left-1/2 -translate-x-1/2 cursor-ns-resize",
                            handle === "sw" && "-bottom-1 -left-1 cursor-nesw-resize",
                            handle === "w" && "-left-1 top-1/2 -translate-y-1/2 cursor-ew-resize",
                          )}
                        />
                      ))}
                    </>
                  )}
                </ContextMenuTrigger>
                {renderLayerContextMenuContent(layer)}
              </ContextMenu>
            );
          })}

          {/* Alignment snap guide lines */}
          {snapGuides.xGuides.map((gx) => (
            <div
              key={`gx_${gx}`}
              className="pointer-events-none absolute inset-y-0 border-l border-dashed border-cyan-400/45"
              style={{ left: gx * scale }}
            />
          ))}
          {snapGuides.yGuides.map((gy) => (
            <div
              key={`gy_${gy}`}
              className="pointer-events-none absolute inset-x-0 border-t border-dashed border-cyan-400/45"
              style={{ top: gy * scale }}
            />
          ))}
          {/* Screen edge distance & equal-margin snap guides */}
          {(() => {
            const otherBoxes = localLayers
              .filter((l) => l.id !== selectedId && l.visible !== false)
              .map((l) => rotatedBounds(l));
            return snapGuides.edgeMargins.map((em) => {
              const axis = em.side === "left" || em.side === "right" ? "x" : "y";
              return (
                <div key={`em_${em.side}`}>
                  <EdgeMarginSegmentView
                    axis={axis}
                    from={em.from}
                    to={em.to}
                    cross={em.cross}
                    margin={em.margin}
                    snapped={em.snapped}
                    scale={scale}
                    otherBoxes={otherBoxes}
                    screenW={size.width}
                    screenH={size.height}
                    round={round}
                  />
                  {em.matchedSegments.map((ms, mIdx) => (
                    <EdgeMarginSegmentView
                      key={`em_${em.side}_match_${mIdx}`}
                      axis={axis}
                      from={ms.from}
                      to={ms.to}
                      cross={ms.cross}
                      margin={ms.margin}
                      snapped
                      scale={scale}
                      otherBoxes={otherBoxes}
                      screenW={size.width}
                      screenH={size.height}
                      round={round}
                    />
                  ))}
                </div>
              );
            });
          })()}
          {/* Equal spacing hints */}
          {snapGuides.spacingGuides.map((sg, idx) =>
            sg.segments.map((seg, sIdx) =>
              sg.axis === "x" ? (
                <div
                  key={`sp_x_${idx}_${sIdx}`}
                  className="pointer-events-none absolute flex items-center justify-center border-x border-amber-400/90"
                  style={{
                    left: seg.from * scale,
                    width: Math.max(1, (seg.to - seg.from) * scale),
                    top: seg.cross * scale - 6,
                    height: 12,
                  }}
                >
                  <span className="h-px w-full bg-amber-400/90" />
                  <span className="absolute -top-3.5 rounded bg-popover/90 px-1 font-mono text-[9px] text-amber-300">
                    {seg.gap}
                  </span>
                </div>
              ) : (
                <div
                  key={`sp_y_${idx}_${sIdx}`}
                  className="pointer-events-none absolute flex items-center justify-center border-y border-amber-400/90"
                  style={{
                    top: seg.from * scale,
                    height: Math.max(1, (seg.to - seg.from) * scale),
                    left: seg.cross * scale - 6,
                    width: 12,
                  }}
                >
                  <span className="h-full w-px bg-amber-400/90" />
                  <span className="absolute left-3.5 rounded bg-popover/90 px-1 font-mono text-[9px] text-amber-300">
                    {seg.gap}
                  </span>
                </div>
              ),
            ),
          )}
        </div>
      </div>
    </div>
  );

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <ResizablePanelGroup
        orientation="vertical"
        defaultLayout={defaultLayout}
        onLayoutChanged={onLayoutChanged}
        className="min-h-0 flex-1"
      >
        <ResizablePanel id="stage" defaultSize="45%" minSize={120} className="flex min-h-0 flex-col gap-1.5 pb-2">
          {stageElement}
          {stageFooter && <div className="flex shrink-0 flex-col gap-1.5">{stageFooter}</div>}
        </ResizablePanel>

        <ResizableHandle
          withHandle
          className="cursor-row-resize transition-colors hover:bg-ring/60 data-[separator=active]:bg-ring [&>div]:bg-border-subtle"
        />

        <ResizablePanel id="editor" defaultSize="55%" minSize={320} className="flex min-h-0 flex-col pt-2">
          <div className="flex min-h-0 flex-1 flex-col gap-2 rounded-lg border border-border bg-card/40 p-2">
            {/* Compact toolbar */}
            <div className="flex shrink-0 flex-wrap items-center justify-between gap-1 border-b border-border pb-1.5">
              <div className="flex flex-wrap items-center gap-1">
                <Input
                  className="h-7 w-20 text-xs font-medium min-[1180px]:w-24 min-[1440px]:w-32"
                  value={designName}
                  aria-label={t("displays.canvas.designName")}
                  onChange={(e) => setDesignName(e.target.value)}
                />
                <ColorField
                  label={t("displays.canvas.backgroundColor")}
                  value={localBg}
                  onChange={(c) => setScene(c, localLayers)}
                />
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="h-7 max-w-24 px-1.5 text-xs min-[1180px]:max-w-36 min-[1180px]:px-2"
                  disabled={disabled}
                  title={localImage ? mediaFileName(localImage) : undefined}
                  onClick={() => void pickBackgroundImage()}
                >
                  <ImageIcon className="mr-1 size-3.5 shrink-0" />
                  <span className="truncate">
                    {localImage ? mediaFileName(localImage) : t("displays.canvas.backgroundImage")}
                  </span>
                </Button>
                {localImage && (
                  <Button
                    type="button"
                    variant="ghost"
                    size="icon-sm"
                    aria-label={t("displays.canvas.clearBackgroundImage")}
                    disabled={disabled}
                    onClick={() => setScene(localBg, localLayers, null)}
                  >
                    <X />
                  </Button>
                )}
                <span className="hidden font-mono text-[11px] text-muted-foreground min-[1360px]:inline">
                  {size.width} × {size.height}
                </span>
              </div>

              <div className="flex flex-wrap items-center gap-1">
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  disabled={disabled || history.length === 0}
                  title={`${t("displays.canvas.undo")} (Ctrl+Z)`}
                  aria-label={t("displays.canvas.undo")}
                  onClick={undo}
                >
                  <Undo2 className="size-3.5" />
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  disabled={disabled || future.length === 0}
                  title={`${t("displays.canvas.redo")} (Ctrl+Y)`}
                  aria-label={t("displays.canvas.redo")}
                  onClick={redo}
                >
                  <Redo2 className="size-3.5" />
                </Button>
                <div className="mx-0.5 h-4 w-px bg-border" aria-hidden="true" />
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  disabled={disabled || !selectedLayer || Boolean(selectedLayer.locked)}
                  title={t("displays.canvas.alignCenter")}
                  aria-label={t("displays.canvas.alignCenter")}
                  onClick={() => selectedLayer && alignLayer(selectedLayer.id, "center")}
                >
                  <AlignCenterVertical className="size-3.5" />
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  disabled={disabled || !selectedLayer || Boolean(selectedLayer.locked)}
                  title={t("displays.canvas.alignMiddle")}
                  aria-label={t("displays.canvas.alignMiddle")}
                  onClick={() => selectedLayer && alignLayer(selectedLayer.id, "middle")}
                >
                  <AlignCenterHorizontal className="size-3.5" />
                </Button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-sm"
                  disabled={disabled || !selectedLayer || Boolean(selectedLayer.locked)}
                  title={t("displays.canvas.alignEqualMargins")}
                  aria-label={t("displays.canvas.alignEqualMargins")}
                  onClick={() => selectedLayer && alignLayer(selectedLayer.id, "equalMargins")}
                >
                  <Focus className="size-3.5" />
                </Button>
                <div className="mx-0.5 h-4 w-px bg-border" aria-hidden="true" />
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="h-7 px-1.5 text-xs min-[1180px]:px-2"
                  disabled={disabled}
                  onClick={() => setShowDesigns(true)}
                >
                  <LayoutGrid className="mr-1 size-3.5" />
                  {t("displays.canvas.designsPickerButton")}
                </Button>
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="h-7 px-1.5 text-xs min-[1180px]:px-2"
                  disabled={disabled}
                  onClick={() => void handleSaveDesign()}
                >
                  <Save className="mr-1 size-3.5" />
                  {t("displays.canvas.saveDesign")}
                </Button>
                {sameSizeCount > 1 && (
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="h-7 px-1.5 text-xs min-[1180px]:px-2"
                    disabled={disabled}
                    onClick={() => onApplySameSize(localBg, localLayers, localImage)}
                  >
                    {t("displays.canvas.applySameSize", { count: sameSizeCount })}
                  </Button>
                )}
                <Button
                  type="button"
                  variant="default"
                  size="sm"
                  className="h-7 px-2 text-xs min-[1180px]:px-2.5"
                  disabled={disabled}
                  onClick={() => onApply(localBg, localLayers, localImage)}
                >
                  {dirty ? t("displays.canvas.applyDirty") : t("displays.canvas.apply")}
                </Button>
              </div>
            </div>

            {/* Two independently-scrollable columns below sticky stage: Widgets/Layers | Properties */}
            <div className="grid min-h-0 flex-1 grid-cols-1 gap-2.5 min-[740px]:grid-cols-[260px_minmax(0,1fr)] min-[1180px]:grid-cols-[310px_minmax(0,1fr)] min-[1440px]:grid-cols-[440px_minmax(0,1fr)] min-[1700px]:grid-cols-[560px_minmax(0,1fr)]">
              {/* Left: Widgets / Layers tabs */}
              <div className="flex min-h-0 min-w-0 flex-1 flex-col gap-2">
                <Segmented<"widgets" | "layers">
                  ariaLabel={t("displays.canvas.leftPanel")}
                  className="shrink-0"
                  value={leftTab}
                  onChange={setLeftTab}
                  options={[
                    { value: "widgets", label: t("displays.canvas.tabWidgets"), icon: <LayoutGrid /> },
                    {
                      value: "layers",
                      label: (
                        <span className="inline-flex items-center gap-1.5">
                          <span>{t("displays.canvas.layers")}</span>
                          <Badge variant="secondary" className="h-4 px-1.5 font-mono text-[10px]">
                            {localLayers.length}
                          </Badge>
                        </span>
                      ),
                      icon: <Layers />,
                    },
                  ]}
                />

                {leftTab === "widgets" ? (
                  <div className="flex min-h-0 flex-1 flex-col">
                    {/* Search + Tabs Header */}
                    <div className="flex shrink-0 flex-col gap-1 border-b border-border">
                      <div className="relative">
                        <Search className="pointer-events-none absolute top-1/2 left-2 size-3.5 -translate-y-1/2 text-muted-foreground" />
                        <Input
                          className="h-7 pr-7 pl-7 text-xs"
                          placeholder={t("displays.canvas.searchWidgets")}
                          value={widgetQuery}
                          onChange={(e) => setWidgetQuery(e.target.value)}
                        />
                        {widgetQuery && (
                          <button
                            type="button"
                            aria-label={t("common.clear")}
                            onClick={() => setWidgetQuery("")}
                            className="absolute top-1/2 right-1.5 -translate-y-1/2 rounded p-0.5 text-muted-foreground transition-colors outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50"
                          >
                            <X className="size-3.5" />
                          </button>
                        )}
                      </div>
                      <Tabs
                        value={widgetFilter}
                        onValueChange={(v) => setWidgetFilter(v as "all" | "mine" | "builtin")}
                        className="gap-0"
                      >
                        <TabsList activateOnFocus variant="line" className="h-7 w-full gap-0 p-0">
                          <TabsTrigger
                            value="all"
                            className="min-w-0 flex-1 basis-0 px-2 py-1 text-xs group-data-horizontal/tabs:after:bottom-0"
                          >
                            {t("displays.canvas.filterAll")}
                          </TabsTrigger>
                          <TabsTrigger
                            value="mine"
                            className="min-w-0 flex-1 basis-0 px-2 py-1 text-xs group-data-horizontal/tabs:after:bottom-0"
                          >
                            <span>{t("displays.html.myWidgets")}</span>
                            <span className="font-mono text-[11px] font-normal text-muted-foreground tabular-nums">
                              {myHtmlWidgets.length}
                            </span>
                          </TabsTrigger>
                          <TabsTrigger
                            value="builtin"
                            className="min-w-0 flex-1 basis-0 px-2 py-1 text-xs group-data-horizontal/tabs:after:bottom-0"
                          >
                            {t("displays.canvas.filterBuiltin")}
                          </TabsTrigger>
                        </TabsList>
                      </Tabs>
                    </div>

                    <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto py-2 pr-1">
                      {/* My widgets section */}
                      {(widgetFilter === "all" || widgetFilter === "mine") && (
                        <section
                          className={cn("flex flex-col gap-2", widgetFilter === "all" && "border-b border-border pb-3")}
                        >
                          <div className="flex min-h-6 items-center justify-between gap-2">
                            <h3 className="min-w-0 truncate text-xs font-medium text-foreground">
                              {t("displays.html.myWidgets")}
                            </h3>
                            <div className="flex shrink-0 items-center gap-1">
                              <Button
                                type="button"
                                variant="ghost"
                                size="icon-xs"
                                title={t("displays.html.importZip")}
                                aria-label={t("displays.html.importZip")}
                                disabled={disabled}
                                onClick={() => void handleImportWidget()}
                              >
                                <Upload />
                              </Button>
                              <Button
                                type="button"
                                variant="outline"
                                size="xs"
                                disabled={disabled}
                                onClick={() => void handleNewWidget()}
                              >
                                <Plus />
                                {t("displays.html.newWidget")}
                              </Button>
                            </div>
                          </div>
                          <HtmlEngineBanner
                            status={engine.status}
                            downloading={engine.downloading}
                            progress={engine.progress}
                            onDownload={() => void engine.download()}
                          />
                          {myHtmlWidgets.length === 0 ? (
                            <p className="rounded-md border border-dashed border-border px-3 py-3 text-center text-xs text-muted-foreground">
                              {queryNorm && hasUserWidgets
                                ? t("plugins.store.noWidgets")
                                : t("displays.html.noMyWidgets")}
                            </p>
                          ) : (
                            <div className="grid grid-cols-2 gap-2 min-[1440px]:grid-cols-3 min-[1700px]:grid-cols-4">
                              {myHtmlWidgets.map(renderHtmlCard)}
                            </div>
                          )}
                        </section>
                      )}

                      {/* Built-in / Store HTML widgets */}
                      {(widgetFilter === "all" || widgetFilter === "builtin") && otherHtmlWidgets.length > 0 && (
                        <section
                          className={cn(
                            "flex flex-col gap-2",
                            filteredBuiltins.length > 0 && "border-b border-border pb-3",
                          )}
                        >
                          <div className="flex min-h-6 items-center justify-between gap-2">
                            <h3 className="min-w-0 truncate text-xs font-medium text-foreground">
                              {t("displays.html.title")}
                            </h3>
                          </div>
                          <div className="grid grid-cols-2 gap-2 min-[1440px]:grid-cols-3 min-[1700px]:grid-cols-4">
                            {otherHtmlWidgets.map(renderHtmlCard)}
                          </div>
                        </section>
                      )}

                      {/* Built-in native widgets */}
                      {(widgetFilter === "all" || widgetFilter === "builtin") && (
                        <section className="flex flex-col gap-2">
                          <div className="flex min-h-6 items-center justify-between gap-2">
                            <h3 className="min-w-0 truncate text-xs font-medium text-foreground">
                              {t("displays.canvas.builtinWidgets")}
                            </h3>
                          </div>
                          {filteredBuiltins.length === 0 ? (
                            otherHtmlWidgets.length === 0 && (
                              <p className="rounded-md border border-dashed border-border px-3 py-3 text-center text-xs text-muted-foreground">
                                {t("plugins.store.noWidgets")}
                              </p>
                            )
                          ) : (
                            <div className="grid grid-cols-2 gap-2 min-[1440px]:grid-cols-3 min-[1700px]:grid-cols-4">
                              {filteredBuiltins.map((item) => (
                                <WidgetPaletteCard
                                  key={item.key}
                                  item={item}
                                  disabled={disabled || localLayers.length >= CANVAS_MAX_LAYERS}
                                  onAdd={() => addWidget(item)}
                                />
                              ))}
                            </div>
                          )}
                        </section>
                      )}
                    </div>
                  </div>
                ) : (
                  <div className="flex min-h-0 flex-1 flex-col gap-1 overflow-y-auto pr-1">
                    {localLayers.length === 0 && (
                      <p className="py-4 text-center text-xs text-muted-foreground">{t("displays.canvas.noLayers")}</p>
                    )}
                    {localLayers.toReversed().map((layer) => {
                      const isSelected = layer.id === selectedId;
                      const visible = layer.visible !== false;
                      const locked = Boolean(layer.locked);
                      return (
                        <ContextMenu key={layer.id}>
                          <ContextMenuTrigger
                            render={
                              <div
                                ref={(el) => {
                                  layerItemRefs.current[layer.id] = el;
                                }}
                                role="button"
                                aria-label={layerSummary(layer, t)}
                                tabIndex={0}
                                draggable={!locked}
                                onDragStart={() => setDragReorderId(layer.id)}
                                onDragOver={(e) => e.preventDefault()}
                                onDrop={() => {
                                  if (!dragReorderId || dragReorderId === layer.id) return;
                                  const from = localLayers.findIndex((l) => l.id === dragReorderId);
                                  const to = localLayers.findIndex((l) => l.id === layer.id);
                                  if (from >= 0 && to >= 0) {
                                    const next = [...localLayers];
                                    const [moved] = next.splice(from, 1);
                                    next.splice(to, 0, moved);
                                    setScene(localBg, next);
                                  }
                                  setDragReorderId(null);
                                }}
                                onClick={() => setSelectedId(layer.id)}
                                onDoubleClick={() => {
                                  if (layer.kind.type === "html") {
                                    void editWidgetCode(layer.id, layer.kind.widget);
                                  } else if (layer.kind.type === "image") {
                                    void pickImageForLayer(layer.id);
                                  }
                                }}
                                onKeyDown={(e) => {
                                  if (e.key === "Enter" || e.key === " ") {
                                    e.preventDefault();
                                    setSelectedId(layer.id);
                                  }
                                }}
                                className={cn(
                                  "flex cursor-pointer items-center gap-1 rounded-md border px-1.5 py-1 text-xs transition-colors",
                                  isSelected
                                    ? "border-ring bg-popover text-foreground"
                                    : "border-border bg-card/60 text-text-secondary hover:text-foreground",
                                  !visible && "opacity-50",
                                )}
                              />
                            }
                          >
                            <GripVertical className="size-3 shrink-0 cursor-grab text-muted-foreground" />
                            <LayerKindIcon type={layer.kind.type} />
                            <span className="min-w-0 flex-1 truncate">{layerSummary(layer, t)}</span>
                            <button
                              type="button"
                              className="rounded p-0.5 hover:bg-muted"
                              title={locked ? t("displays.canvas.unlock") : t("displays.canvas.lock")}
                              onClick={(e) => {
                                e.stopPropagation();
                                updateLayer(layer.id, { locked: !locked });
                              }}
                            >
                              {locked ? (
                                <Lock className="size-3 text-amber-400" />
                              ) : (
                                <Unlock className="size-3 opacity-50" />
                              )}
                            </button>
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
                              className="rounded p-0.5 hover:bg-muted"
                              title={t("displays.canvas.duplicate")}
                              onClick={(e) => {
                                e.stopPropagation();
                                duplicateLayer(layer.id);
                              }}
                            >
                              <Copy className="size-3" />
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
                          </ContextMenuTrigger>
                          {renderLayerContextMenuContent(layer)}
                        </ContextMenu>
                      );
                    })}
                  </div>
                )}
              </div>

              {/* Right: Independently scrollable Properties */}
              <div
                data-testid="canvas-properties-scroll"
                className="min-h-0 min-w-0 flex-1 overflow-x-hidden overflow-y-auto pr-1"
              >
                <CanvasProperties
                  layer={selectedLayer}
                  screenWidth={size.width}
                  screenHeight={size.height}
                  screenRound={round}
                  sensors={sensors}
                  disabled={disabled}
                  onUpdateLayer={(id, patch) => updateLayer(id, patch)}
                  onUpdateKind={updateLayerKind}
                  htmlWidgets={htmlWidgets}
                  onEditCode={(widgetId) => void editWidgetCode(selectedLayer?.id ?? "", widgetId)}
                  onExportWidget={(widgetId) => void handleExportWidget(widgetId)}
                  engineStatus={engine.status}
                  engineDownloading={engine.downloading}
                  engineProgress={engine.progress}
                  onDownloadEngine={() => void engine.download()}
                />
              </div>
            </div>
          </div>
        </ResizablePanel>
      </ResizablePanelGroup>

      {/* Unified Templates & My Designs Picker Dialog */}
      <DesignsDialog
        open={showDesigns}
        onOpenChange={setShowDesigns}
        width={size.width}
        height={size.height}
        round={round}
        templates={templates}
        savedDesigns={savedDesigns}
        onApplyTemplate={(tpl) => {
          const inst = instantiateTemplate(tpl, size.width, size.height);
          setDesignName(templateName(tpl));
          setScene(inst.background_color, inst.layers, null);
          setSelectedId(inst.layers.at(-1)?.id ?? null);
        }}
        onApplySaved={(name, bg, nextLayers, image) => {
          setDesignName(name);
          setScene(bg, nextLayers, image);
          setSelectedId(nextLayers.at(-1)?.id ?? null);
          onApply(bg, nextLayers, image);
        }}
        onDuplicateTemplate={(tpl) => {
          void (async () => {
            try {
              const inst = instantiateTemplate(tpl, size.width, size.height);
              await saveCanvas({
                id: `d_${Date.now().toString(36)}`,
                name: `${templateName(tpl)} (${t("displays.html.copy")})`,
                width: size.width,
                height: size.height,
                round,
                background_color: inst.background_color,
                background: null,
                layers: inst.layers,
                updated_at: Date.now(),
              });
              refreshSaved();
              notify.success(t("displays.canvas.savedNotice"));
            } catch (e) {
              notify.error(errorMessage(e));
            }
          })();
        }}
        onExportTemplate={(tpl) => {
          void (async () => {
            try {
              const safeId = tpl.id.replaceAll(/[^a-zA-Z0-9_-]/g, "_");
              const dest = await saveDialog({
                defaultPath: `${safeId}.zip`,
                filters: [{ name: "ZIP", extensions: ["zip"] }],
              });
              if (!dest) return;
              const inst = instantiateTemplate(tpl, size.width, size.height);
              await exportCanvasDataZip(
                {
                  id: safeId,
                  name: templateName(tpl),
                  width: size.width,
                  height: size.height,
                  round,
                  background_color: inst.background_color,
                  background: null,
                  layers: inst.layers,
                  updated_at: Date.now(),
                },
                dest,
              );
              notify.success(t("displays.canvas.exported"));
            } catch (e) {
              notify.error(errorMessage(e));
            }
          })();
        }}
        onExportSaved={(id) => {
          void (async () => {
            try {
              const dest = await saveDialog({
                defaultPath: `${id}.zip`,
                filters: [{ name: "ZIP", extensions: ["zip"] }],
              });
              if (!dest) return;
              await exportCanvasZip(id, dest);
              notify.success(t("displays.canvas.exported"));
            } catch (e) {
              notify.error(errorMessage(e));
            }
          })();
        }}
        onImport={() => void handleImportDesign()}
        onRenameSaved={(id, name) => {
          void renameCanvas(id, name).then(refreshSaved);
        }}
        onDuplicateSaved={(id) => {
          const orig = savedDesigns.find((d) => d.id === id);
          if (!orig) return;
          void duplicateCanvas(
            id,
            `d_${Date.now().toString(36)}`,
            `${orig.name} (${t("displays.html.copy")})`,
            Date.now(),
          ).then(refreshSaved);
        }}
        onDeleteSaved={(id) => {
          void deleteCanvas(id).then(refreshSaved);
        }}
      />

      {editingWidgetId && (
        <HtmlWidgetEditor
          widgetId={editingWidgetId}
          onClose={() => {
            setEditingWidgetId(null);
            void engine.refresh();
          }}
          onSaved={() => {
            reloadWidgets();
            refreshStagePreview();
          }}
        />
      )}

      <AlertDialog open={showEngineDialog} onOpenChange={setShowEngineDialog}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("displays.html.enginePromptTitle")}</AlertDialogTitle>
            <AlertDialogDescription>{t("displays.html.enginePromptBody")}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={engine.downloading}>{t("common.cancel")}</AlertDialogCancel>
            <AlertDialogAction
              disabled={engine.downloading}
              onClick={() => {
                void engine.download().then((next) => {
                  if (next?.installed) setShowEngineDialog(false);
                });
              }}
            >
              {engine.downloading ? t("displays.html.downloadingEngine") : t("displays.html.downloadEngine")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}
