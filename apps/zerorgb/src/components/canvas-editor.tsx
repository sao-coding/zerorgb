import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Activity,
  Clock,
  Code2,
  Copy,
  Eye,
  EyeOff,
  Gauge,
  GripVertical,
  Image as ImageIcon,
  Layers,
  LayoutGrid,
  Plus,
  Save,
  Trash2,
  Type,
  Upload,
  X,
} from "lucide-react";
import { open, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import { ColorField } from "@/components/color-field";
import { CanvasGallery } from "@/components/canvas-gallery";
import { CanvasProperties } from "@/components/canvas-properties";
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
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Segmented } from "@/components/ui/segmented";
import { useHtmlEngine } from "@/hooks/use-html-engine";
import { useSensors } from "@/hooks/use-sensors";
import {
  deleteCanvas,
  displayPreview,
  duplicateCanvas,
  errorMessage,
  exportCanvasZip,
  importDesignZip,
  listCanvases,
  previewWidgetSample,
  renameCanvas,
  saveCanvas,
} from "@/lib/api";
import { instantiateTemplate, listDesignTemplates, templateFits, type DesignTemplate } from "@/lib/design-templates";
import { effectiveSize, mediaFileName } from "@/lib/display-utils";
import {
  createHtmlWidget,
  exportHtmlWidget,
  importHtmlWidget,
  listHtmlWidgets,
  type HtmlWidgetSummary,
} from "@/lib/html-widgets";
import { notify } from "@/lib/notify";
import type { CanvasLayer, DisplayInfo, ParamValue, Rgb, SavedCanvasSummary } from "@/types/api";
import { cn } from "cn";

export const CANVAS_MAX_LAYERS = 24;
const SNAP_THRESHOLD = 6;
const MIN_LAYER_SIZE = 12;
const MAX_HISTORY = 60;

type ResizeHandle = "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w";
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
  onApply: (backgroundColor: Rgb, layers: CanvasLayer[], background: string | null) => void;
  onApplySameSize: (backgroundColor: Rgb, layers: CanvasLayer[], background: string | null) => void;
}

interface Snapshot {
  bg: Rgb;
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

function LayerKindIcon({ type }: { type: CanvasLayer["kind"]["type"] }) {
  if (type === "image") return <ImageIcon className="size-3.5 shrink-0" />;
  if (type === "text") return <Type className="size-3.5 shrink-0" />;
  if (type === "ring") return <Gauge className="size-3.5 shrink-0" />;
  if (type === "clock" || type === "date") return <Clock className="size-3.5 shrink-0" />;
  if (type === "html") return <Code2 className="size-3.5 shrink-0" />;
  return <Activity className="size-3.5 shrink-0" />;
}

function WidgetPaletteCard({ item, disabled, onAdd }: { item: PaletteItem; disabled?: boolean; onAdd: () => void }) {
  const { t } = useTranslation();
  const [thumb, setThumb] = useState<string | undefined>(() => sampleThumbCache.get(item.key));

  useEffect(() => {
    if (thumb || item.key === "image") return;
    let dead = false;
    const [w, h] = item.sampleSize;
    previewWidgetSample(
      { id: item.key, kind: item.make(), x: 0, y: 0, w, h, rotation: 0, opacity: 1, visible: true },
      w,
      h,
    )
      .then((url) => {
        sampleThumbCache.set(item.key, url);
        if (!dead) setThumb(url);
      })
      .catch(() => {});
    return () => {
      dead = true;
    };
  }, [item, thumb]);

  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onAdd}
      className="flex flex-col items-center gap-1 rounded-md border border-border bg-card/60 p-1.5 text-center transition-colors hover:border-ring disabled:opacity-40"
    >
      <div className="flex h-11 w-full items-center justify-center overflow-hidden rounded bg-[#0b0d12]">
        {thumb ? (
          <img src={thumb} alt="" className="max-h-full max-w-full object-contain" />
        ) : (
          <LayerKindIcon type={item.make().type} />
        )}
      </div>
      <span className="w-full truncate text-[10px] font-medium text-text-secondary">{t(item.labelKey)}</span>
    </button>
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
  onApply,
  onApplySameSize,
}: CanvasEditorProps) {
  const { t } = useTranslation();
  const sensors = useSensors();
  const size = effectiveSize(info, rotation);
  const round = info.shape === "circle";
  /** Wide bars get the whole row for the stage; palette and properties sit below it. */
  const wideScreen = size.width / size.height > 1.6;

  const [designName, setDesignName] = useState(() => t("displays.canvas.untitledDesign"));
  const [localBg, setLocalBg] = useState<Rgb>(backgroundColor);
  const [localLayers, setLocalLayers] = useState<CanvasLayer[]>(layers);
  const [selectedId, setSelectedId] = useState<string | null>(() => layers.at(-1)?.id ?? null);
  const [leftTab, setLeftTab] = useState<"widgets" | "layers">("widgets");
  const [showPresets, setShowPresets] = useState(false);
  const [templates, setTemplates] = useState<DesignTemplate[]>([]);
  const [localImage, setLocalImage] = useState<string | null>(background);
  const [htmlWidgets, setHtmlWidgets] = useState<HtmlWidgetSummary[]>([]);
  const [editingWidgetId, setEditingWidgetId] = useState<string | null>(null);
  const [promptedEngine, setPromptedEngine] = useState(false);
  const [showEngineDialog, setShowEngineDialog] = useState(false);
  const [savedDesigns, setSavedDesigns] = useState<SavedCanvasSummary[]>([]);
  const [dragReorderId, setDragReorderId] = useState<string | null>(null);
  const [snapGuides, setSnapGuides] = useState<{ x: number | null; y: number | null }>({ x: null, y: null });

  const [history, setHistory] = useState<Snapshot[]>([]);
  const [future, setFuture] = useState<Snapshot[]>([]);

  const [backendFrame, setBackendFrame] = useState<string | undefined>();
  const stageRef = useRef<HTMLDivElement>(null);
  const [stageWidth, setStageWidth] = useState(320);
  const dragRef = useRef<DragState | null>(null);

  const commitHistory = useCallback((prevBg: Rgb, prevLayers: CanvasLayer[]) => {
    setHistory((h) => [...h.slice(-(MAX_HISTORY - 1)), { bg: prevBg, layers: structuredClone(prevLayers) }]);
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
    displayPreview(deviceId, displayId, "", "cover", rotation, {
      mode: "canvas",
      background_color: localBg,
      ...(localImage ? { background: localImage } : {}),
      layers: localLayers,
    })
      .then((url) => setBackendFrame(url))
      .catch(() => {});
  }, [deviceId, displayId, rotation, localBg, localImage, localLayers]);

  // Backend WYSIWYG preview (150ms debounce)
  useEffect(() => {
    if (!deviceId || !displayId) return;
    const timer = setTimeout(() => {
      refreshStagePreview();
    }, 150);
    return () => {
      clearTimeout(timer);
    };
  }, [deviceId, displayId, refreshStagePreview]);

  const selectedLayer = useMemo(() => localLayers.find((l) => l.id === selectedId) ?? null, [localLayers, selectedId]);

  const setScene = useCallback(
    (nextBg: Rgb, nextLayers: CanvasLayer[], record = true) => {
      if (record) commitHistory(localBg, localLayers);
      setLocalBg(nextBg);
      setLocalLayers(nextLayers);
    },
    [commitHistory, localBg, localLayers],
  );

  const reloadWidgets = useCallback(() => {
    listHtmlWidgets()
      .then((list) => {
        setHtmlWidgets(list);
      })
      .catch(() => {});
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
    if (!showPresets) return;
    void listDesignTemplates().then(setTemplates);
  }, [showPresets]);

  /** Add an HTML widget at its default size (shrunk to fit the screen), centered. */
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
    const next: CanvasLayer = {
      id: newLayerId(),
      kind: { type: "html", widget: item.manifest.id, version: item.manifest.version ?? null, params: defaults },
      x: Math.round((size.width - w) / 2),
      y: Math.round((size.height - h) / 2),
      w,
      h,
      rotation: 0,
      opacity: 1,
      visible: true,
    };
    setScene(localBg, [...localLayers, next]);
    setSelectedId(next.id);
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
        setDesignName(res.name);
        setLocalImage(null);
        setScene(inst.background_color, inst.layers);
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
    if (found?.built_in && !found.installed) {
      const copyId = `${widgetId}-${Date.now().toString(36)}`;
      try {
        await createHtmlWidget(copyId, `${found.manifest.name} (${t("displays.html.copy")})`, widgetId);
        updateLayerKind(layerId, (k) => (k.type === "html" ? { ...k, widget: copyId, version: null } : k));
        reloadWidgets();
        setEditingWidgetId(copyId);
      } catch (e) {
        notify.error(errorMessage(e));
      }
      return;
    }
    setEditingWidgetId(widgetId);
  };

  const addWidget = (item: PaletteItem) => {
    if (disabled || localLayers.length >= CANVAS_MAX_LAYERS) return;
    const [rw, rh] = item.refSize;
    const maxW = size.width * 0.4;
    const maxH = size.height * 0.4;
    const s = Math.min(1, maxW / rw, maxH / rh);
    const w = Math.max(MIN_LAYER_SIZE, Math.round(rw * s));
    const h = Math.max(MIN_LAYER_SIZE, Math.round(rh * s));
    const next: CanvasLayer = {
      id: newLayerId(),
      kind: item.make(),
      x: Math.round((size.width - w) / 2),
      y: Math.round((size.height - h) / 2),
      w,
      h,
      rotation: 0,
      opacity: 1,
      visible: true,
    };
    setScene(localBg, [...localLayers, next]);
    setSelectedId(next.id);
  };

  const updateLayer = useCallback(
    (id: string, patch: Partial<CanvasLayer>, record = true) => {
      const next = localLayers.map((l) => (l.id === id ? { ...l, ...patch } : l));
      setScene(localBg, next, record);
    },
    [localBg, localLayers, setScene],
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
      const copy: CanvasLayer = {
        ...structuredClone(src),
        id: newLayerId(),
        x: src.x + 12,
        y: src.y + 12,
      };
      setScene(localBg, [...localLayers, copy]);
      setSelectedId(copy.id);
    },
    [localBg, localLayers, setScene],
  );

  const deleteLayer = useCallback(
    (id: string) => {
      const next = localLayers.filter((l) => l.id !== id);
      setScene(localBg, next);
      if (selectedId === id) setSelectedId(next.at(-1)?.id ?? null);
    },
    [localBg, localLayers, selectedId, setScene],
  );

  const undo = useCallback(() => {
    const prev = history.at(-1);
    if (!prev) return;
    setHistory((h) => h.slice(0, -1));
    setFuture((f) => [...f, { bg: localBg, layers: structuredClone(localLayers) }]);
    setLocalBg(prev.bg);
    setLocalLayers(prev.layers);
  }, [history, localBg, localLayers]);

  const redo = useCallback(() => {
    const next = future.at(-1);
    if (!next) return;
    setFuture((f) => f.slice(0, -1));
    setHistory((h) => [...h, { bg: localBg, layers: structuredClone(localLayers) }]);
    setLocalBg(next.bg);
    setLocalLayers(next.layers);
  }, [future, localBg, localLayers]);

  // Keyboard shortcuts
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") {
        e.preventDefault();
        if (e.shiftKey) redo();
        else undo();
        return;
      }
      if (!selectedLayer) return;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "d") {
        e.preventDefault();
        duplicateLayer(selectedLayer.id);
        return;
      }
      if (e.key === "Delete" || e.key === "Backspace") {
        e.preventDefault();
        deleteLayer(selectedLayer.id);
        return;
      }
      const step = e.shiftKey ? 10 : 1;
      if (e.key === "ArrowLeft") {
        e.preventDefault();
        updateLayer(selectedLayer.id, { x: selectedLayer.x - step });
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        updateLayer(selectedLayer.id, { x: selectedLayer.x + step });
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        updateLayer(selectedLayer.id, { y: selectedLayer.y - step });
      } else if (e.key === "ArrowDown") {
        e.preventDefault();
        updateLayer(selectedLayer.id, { y: selectedLayer.y + step });
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [selectedLayer, undo, redo, duplicateLayer, deleteLayer, updateLayer]);

  // Pointer drag / resize with snapping
  useEffect(() => {
    const onPointerMove = (e: PointerEvent) => {
      const d = dragRef.current;
      if (!d) return;
      const dx = (e.clientX - d.startX) / scale;
      const dy = (e.clientY - d.startY) / scale;

      if (d.kind === "move") {
        let nx = Math.round(d.origX + dx);
        let ny = Math.round(d.origY + dy);
        let gx: number | null = null;
        let gy: number | null = null;

        const xTargets = [0, size.width / 2, size.width];
        const yTargets = [0, size.height / 2, size.height];
        for (const other of localLayers) {
          if (other.id === d.id || other.visible === false) continue;
          xTargets.push(other.x, other.x + other.w / 2, other.x + other.w);
          yTargets.push(other.y, other.y + other.h / 2, other.y + other.h);
        }

        const xAnchors = [
          { off: 0, pos: nx },
          { off: d.w / 2, pos: nx + d.w / 2 },
          { off: d.w, pos: nx + d.w },
        ];
        for (const tVal of xTargets) {
          const hit = xAnchors.find((a) => Math.abs(a.pos - tVal) <= SNAP_THRESHOLD);
          if (hit) {
            nx = Math.round(tVal - hit.off);
            gx = tVal;
            break;
          }
        }

        const yAnchors = [
          { off: 0, pos: ny },
          { off: d.h / 2, pos: ny + d.h / 2 },
          { off: d.h, pos: ny + d.h },
        ];
        for (const tVal of yTargets) {
          const hit = yAnchors.find((a) => Math.abs(a.pos - tVal) <= SNAP_THRESHOLD);
          if (hit) {
            ny = Math.round(tVal - hit.off);
            gy = tVal;
            break;
          }
        }

        setSnapGuides({ x: gx, y: gy });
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
        if (e.shiftKey && d.origW > 0 && d.origH > 0) {
          const aspect = d.origW / d.origH;
          if (d.handle === "n" || d.handle === "s") {
            nw = Math.max(MIN_LAYER_SIZE, Math.round(nh * aspect));
          } else {
            nh = Math.max(MIN_LAYER_SIZE, Math.round(nw / aspect));
          }
        }
        setLocalLayers((prev) => prev.map((l) => (l.id === d.id ? { ...l, x: nx, y: ny, w: nw, h: nh } : l)));
      }
    };
    const onPointerUp = () => {
      if (dragRef.current) {
        dragRef.current = null;
        setSnapGuides({ x: null, y: null });
      }
    };
    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
    };
  }, [scale, size.width, size.height, localLayers]);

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
  const matchingTemplates = templates.filter((tpl) => templateFits(tpl.targets, size.width, size.height, round));

  const pickBackgroundImage = async () => {
    try {
      const extensions = info.layers?.h264
        ? ["png", "jpg", "jpeg", "gif", "mp4", "mov", "wmv", "avi", "mkv"]
        : ["png", "jpg", "jpeg", "gif"];
      const chosen = await open({
        multiple: false,
        directory: false,
        title: t("displays.pickTitle"),
        filters: [{ name: t("displays.pickFilter"), extensions }],
      });
      if (typeof chosen === "string") setLocalImage(chosen);
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-col gap-3 rounded-lg border border-border bg-card/40 p-3">
        {/* Top bar */}
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border pb-2.5">
          <div className="flex flex-wrap items-center gap-2">
            <Input
              className="h-7 w-40 text-xs font-medium"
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
              className="h-7 max-w-44 text-xs"
              disabled={disabled}
              title={localImage ?? undefined}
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
                onClick={() => setLocalImage(null)}
              >
                <X />
              </Button>
            )}
            <span className="font-mono text-xs text-muted-foreground">
              {size.width} × {size.height}
            </span>
          </div>
          <div className="flex flex-wrap items-center gap-1.5">
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-7 text-xs"
              disabled={disabled}
              onClick={() => setShowPresets((v) => !v)}
            >
              <LayoutGrid className="mr-1 size-3.5" />
              {t("displays.canvas.templates")}
            </Button>
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-7 text-xs"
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
                className="h-7 text-xs"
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
              className="h-7 text-xs"
              disabled={disabled}
              onClick={() => onApply(localBg, localLayers, localImage)}
            >
              {dirty ? t("displays.canvas.applyDirty") : t("displays.canvas.apply")}
            </Button>
          </div>
        </div>

        {showPresets && (
          <div className="grid grid-cols-2 gap-2 rounded-md border border-border bg-background/60 p-2 sm:grid-cols-4">
            {matchingTemplates.length === 0 && (
              <p className="col-span-full py-2 text-center text-xs text-muted-foreground">
                {t("displays.canvas.noTemplates")}
              </p>
            )}
            {matchingTemplates.map((p) => (
              <button
                key={p.id}
                type="button"
                onClick={() => {
                  const inst = instantiateTemplate(p, size.width, size.height);
                  setDesignName(templateName(p));
                  setLocalImage(null);
                  setScene(inst.background_color, inst.layers);
                  setSelectedId(inst.layers.at(-1)?.id ?? null);
                  setShowPresets(false);
                }}
                className="flex flex-col items-start gap-0.5 rounded border border-border bg-card px-2.5 py-1.5 text-left text-xs hover:border-ring"
              >
                <span className="font-medium text-foreground">{templateName(p)}</span>
                <span className="text-[11px] text-muted-foreground">
                  {p.layers.length} {t("displays.canvas.layersCount")}
                </span>
              </button>
            ))}
          </div>
        )}

        {/* 3-column editor */}
        <div
          className={cn(
            "grid grid-cols-1 gap-3",
            wideScreen ? "lg:grid-cols-[240px_minmax(0,1fr)]" : "lg:grid-cols-[240px_minmax(0,1fr)_300px]",
          )}
        >
          {/* Left: Widgets / Layers tabs */}
          <div className="flex flex-col gap-2">
            <Segmented<"widgets" | "layers">
              ariaLabel={t("displays.canvas.leftPanel")}
              value={leftTab}
              onChange={setLeftTab}
              options={[
                { value: "widgets", label: t("displays.canvas.tabWidgets"), icon: <LayoutGrid /> },
                {
                  value: "layers",
                  label: `${t("displays.canvas.layers")} (${localLayers.length})`,
                  icon: <Layers />,
                },
              ]}
            />

            {leftTab === "widgets" ? (
              <div className="flex max-h-[460px] flex-col gap-2 overflow-y-auto pr-0.5">
                <div className="flex flex-col gap-2 border-b border-border pb-2">
                  <div className="flex items-center justify-between gap-1 ">
                    <span className="text-[11px] font-medium text-text-secondary">{t("displays.html.title")}</span>
                    <div className="flex items-center gap-1">
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon-sm"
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
                        size="sm"
                        className="h-6 text-[11px]"
                        disabled={disabled}
                        onClick={() => void handleNewWidget()}
                      >
                        <Plus className="mr-1 size-3" />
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
                  <div className="grid grid-cols-2 gap-1.5">
                    {htmlWidgets.map((item) => (
                      <button
                        key={item.manifest.id}
                        type="button"
                        disabled={disabled || localLayers.length >= CANVAS_MAX_LAYERS}
                        onClick={() => insertHtmlWidget(item)}
                        className="flex flex-col items-center gap-1 rounded-md border border-border bg-card/60 p-1.5 text-center transition-colors hover:border-ring disabled:opacity-40"
                      >
                        <div className="flex h-11 w-full items-center justify-center overflow-hidden rounded bg-[#0b0d12]">
                          {item.thumbnail_data_url ? (
                            <img
                              src={item.thumbnail_data_url}
                              alt=""
                              className="max-h-full max-w-full object-contain"
                            />
                          ) : (
                            <Code2 className="size-3.5 text-muted-foreground" />
                          )}
                        </div>
                        <span className="w-full truncate text-[10px] font-medium text-text-secondary">
                          {item.manifest.name}
                        </span>
                      </button>
                    ))}
                  </div>
                </div>
                <div className="grid grid-cols-2 gap-1.5">
                  {PALETTE_ITEMS.map((item) => (
                    <WidgetPaletteCard
                      key={item.key}
                      item={item}
                      disabled={disabled || localLayers.length >= CANVAS_MAX_LAYERS}
                      onAdd={() => addWidget(item)}
                    />
                  ))}
                </div>
              </div>
            ) : (
              <div className="flex max-h-[460px] flex-col gap-1 overflow-y-auto pr-0.5">
                {localLayers.length === 0 && (
                  <p className="py-4 text-center text-xs text-muted-foreground">{t("displays.canvas.noLayers")}</p>
                )}
                {localLayers.toReversed().map((layer) => {
                  const isSelected = layer.id === selectedId;
                  const visible = layer.visible !== false;
                  return (
                    <div
                      key={layer.id}
                      role="button"
                      tabIndex={0}
                      draggable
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
                    >
                      <GripVertical className="size-3 shrink-0 cursor-grab text-muted-foreground" />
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
                    </div>
                  );
                })}
              </div>
            )}
          </div>

          {/* Center: Backend-rendered WYSIWYG canvas + HTML hit/resize overlay */}
          <div
            className={cn(
              "flex items-start justify-center self-start rounded-lg bg-[#0F0F11] p-3",
              wideScreen && "lg:order-first lg:col-span-2",
            )}
          >
            <div
              ref={stageRef}
              onPointerDown={() => setSelectedId(null)}
              className={cn("relative select-none overflow-hidden border border-border-subtle", !round && "rounded-md")}
              style={{
                width: wideScreen ? "100%" : "min(360px, 100%)",
                aspectRatio: `${size.width} / ${size.height}`,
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
                const rot = layer.rotation ?? 0;
                return (
                  <div
                    key={layer.id}
                    onPointerDown={(e) => {
                      if (disabled) return;
                      e.stopPropagation();
                      commitHistory(localBg, localLayers);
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
                    }}
                    className={cn(
                      "absolute cursor-move",
                      isSelected ? "ring-1 ring-cyan-400" : "hover:ring-1 hover:ring-white/30",
                    )}
                    style={{
                      left: layer.x * scale,
                      top: layer.y * scale,
                      width: layer.w * scale,
                      height: layer.h * scale,
                      transform: rot ? `rotate(${rot}deg)` : undefined,
                      transformOrigin: "center center",
                    }}
                  >
                    {isSelected &&
                      HANDLES.map((handle) => (
                        <div
                          key={handle}
                          onPointerDown={(e) => {
                            if (disabled) return;
                            e.stopPropagation();
                            commitHistory(localBg, localLayers);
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
                  </div>
                );
              })}

              {snapGuides.x !== null && (
                <div
                  className="pointer-events-none absolute inset-y-0 w-px bg-cyan-400/80"
                  style={{ left: snapGuides.x * scale }}
                />
              )}
              {snapGuides.y !== null && (
                <div
                  className="pointer-events-none absolute inset-x-0 h-px bg-cyan-400/80"
                  style={{ top: snapGuides.y * scale }}
                />
              )}
            </div>
          </div>

          {/* Right: 3-section properties */}
          <div className="min-w-0">
            <CanvasProperties
              layer={selectedLayer}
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

      {/* Saved Designs Gallery */}
      <CanvasGallery
        width={size.width}
        height={size.height}
        round={round}
        designs={savedDesigns}
        onLoadDesign={(name, bg, nextLayers, image) => {
          setDesignName(name);
          setLocalImage(image);
          setScene(bg, nextLayers);
          setSelectedId(nextLayers.at(-1)?.id ?? null);
          onApply(bg, nextLayers, image);
        }}
        onExport={(id) => {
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
        onRename={(id, name) => {
          void renameCanvas(id, name).then(refreshSaved);
        }}
        onDuplicate={(id) => {
          const orig = savedDesigns.find((d) => d.id === id);
          if (!orig) return;
          void duplicateCanvas(id, `d_${Date.now().toString(36)}`, `${orig.name} (Copy)`, Date.now()).then(
            refreshSaved,
          );
        }}
        onDelete={(id) => {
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
