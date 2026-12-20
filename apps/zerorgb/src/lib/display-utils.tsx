import { useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { FileImage, ImageIcon, Layers, Power, TriangleAlert } from "lucide-react";
import { useTranslation } from "react-i18next";
import { notify } from "@/lib/notify";
import { t as tr } from "@/lib/i18n";
import { errorMessage, importCanvasAsset } from "@/lib/api";
import { useMediaPreview } from "@/hooks/use-media-preview";
import { useLivePreview } from "@/hooks/use-live-preview";
import { Button } from "@/components/ui/button";
import type { CanvasLayer, DisplayInfo, DisplayMode, DisplayState, FitMode, Rgb } from "@/types/api";
import { cn } from "cn";

/** Content tabs: Off, Solid color, Image / GIF (media) and Design (canvas). */
export type DisplayKind = "off" | "color" | "media" | "canvas";

export interface DisplayDraft {
  kind: DisplayKind;
  color: string;
  path: string;
  fit: FitMode;
  rotation: number;
  brightness: number;
  hardwareLayers?: boolean | null;
  canvasBackgroundColor: Rgb;
  canvasBackground: string | null;
  canvasLayers: CanvasLayer[];
}

export const DISPLAY_FITS: { value: FitMode; key: string }[] = [
  { value: "cover", key: "fitCover" },
  { value: "contain", key: "fitContain" },
  { value: "stretch", key: "fitStretch" },
];

/**
 * Size of the picture the viewer sees: the panel's own size turned by the user's rotation and the
 * mounting offset (`rotation_offset`). A 480×1920 panel mounted with offset 90 is a 1920×480 bar.
 */
export function effectiveSize(
  info: Pick<DisplayInfo, "width" | "height" | "rotation_offset">,
  rotation?: number,
): { width: number; height: number } {
  const eff = ((((rotation ?? 0) + (info.rotation_offset ?? 0)) % 360) + 360) % 360;
  return eff % 180 === 90 ? { width: info.height, height: info.width } : { width: info.width, height: info.height };
}

export const DISPLAY_EXTENSIONS = ["png", "jpg", "jpeg", "gif"];

export function toDisplayDraft(state?: DisplayState): DisplayDraft {
  const d: DisplayDraft = {
    kind: "off",
    color: "#ffffff",
    path: "",
    fit: "cover",
    rotation: state?.rotation ?? 0,
    brightness: state?.brightness ?? 80,
    hardwareLayers: state?.hardware_layers ?? null,
    canvasBackgroundColor: "#000000",
    canvasBackground: null,
    canvasLayers: [],
  };
  if (state?.mode.mode === "color") return { ...d, kind: "color", color: state.mode.color };
  if (state?.mode.mode === "media") {
    return { ...d, kind: "media", path: state.mode.path, fit: state.mode.fit ?? "cover" };
  }
  if (state?.mode.mode === "canvas") {
    return {
      ...d,
      kind: "canvas",
      canvasBackgroundColor: state.mode.background_color ?? "#000000",
      canvasBackground: state.mode.background ?? null,
      canvasLayers: state.mode.layers ?? [],
    };
  }
  return d;
}

export function toDisplayState(d: DisplayDraft): DisplayState | null {
  const base = {
    brightness: d.brightness,
    rotation: d.rotation,
    ...(d.hardwareLayers != null ? { hardware_layers: d.hardwareLayers } : {}),
  };
  if (d.kind === "off") return { mode: { mode: "off" }, ...base };
  if (d.kind === "color") return { mode: { mode: "color", color: d.color }, ...base };
  if (d.kind === "canvas") {
    return {
      mode: {
        mode: "canvas",
        background_color: d.canvasBackgroundColor,
        ...(d.canvasBackground ? { background: d.canvasBackground } : {}),
        layers: d.canvasLayers,
      },
      ...base,
    };
  }
  if (!d.path) return null;
  return { mode: { mode: "media", path: d.path, fit: d.fit }, ...base };
}

export const mediaFileName = (path: string) => path.split(/[\\/]/).pop() ?? path;

export const isSupportedMedia = (path: string) =>
  DISPLAY_EXTENSIONS.includes(path.split(".").pop()?.toLowerCase() ?? "");

function objectFitFor(fit: FitMode | undefined): "cover" | "contain" | "fill" {
  if (fit === "contain") return "contain";
  if (fit === "stretch") return "fill";
  return "cover";
}

function mediaErrorText(t: (key: string) => string, preview: ReturnType<typeof useMediaPreview>): string {
  switch (preview.errorCode) {
    case "missing":
      return t("displays.fileMissingHint");
    case "unsupported":
      return t("displays.unsupportedFile");
    case "too_large":
      return t("displays.fileTooLarge");
    default:
      return preview.error ? `${t("displays.previewFailed")}: ${preview.error}` : t("displays.previewFailed");
  }
}

export const STAGE_OUTER_CLASS = "flex w-full items-center justify-center rounded-lg bg-[#0F0F11] p-1.5";

export function stageBoxStyle(
  size: { width: number; height: number },
  bg: string,
  round: boolean,
): React.CSSProperties {
  const aspect = size.width / Math.max(1, size.height);
  return {
    width: `min(calc(34vh * ${aspect.toFixed(4)}), 100%)`,
    aspectRatio: `${size.width} / ${size.height}`,
    borderRadius: round ? "50%" : undefined,
    backgroundColor: bg,
  };
}

/**
 * Large upright display preview (never rotated). The aspect ratio is the viewer's view of the
 * panel (rotation and `rotation_offset` included), so a wide 8.8" bar stays a wide bar. Gauges and
 * panels show the real frame drawn by the runtime when `deviceId` and `displayId` are given.
 */
export function DisplayStagePreview({
  info,
  mode,
  rotation,
  deviceId,
  displayId,
  className,
}: {
  info: Pick<DisplayInfo, "width" | "height" | "shape" | "rotation_offset">;
  mode?: DisplayMode;
  rotation?: number;
  deviceId?: string;
  displayId?: string;
  className?: string;
}) {
  const { t } = useTranslation();
  const mediaPath = mode?.mode === "media" ? mode.path : undefined;
  const fit: FitMode = mode?.mode === "media" ? (mode.fit ?? "cover") : "cover";
  const preview = useMediaPreview(mediaPath);
  const round = info.shape === "circle";
  const bg =
    mode?.mode === "color" ? mode.color : mode?.mode === "canvas" ? (mode.background_color ?? "#000000") : "#000000";
  const size = effectiveSize(info, rotation);
  const wide = size.width / size.height > 1.6;
  const dpr = typeof window !== "undefined" ? Math.min(3, Math.max(1, window.devicePixelRatio || 1)) : 1;
  const boxRef = useRef<HTMLDivElement>(null);
  const [measuredEdge, setMeasuredEdge] = useState(0);
  useEffect(() => {
    const el = boxRef.current;
    if (!el) return;
    const update = () => {
      const next = Math.max(el.clientWidth, el.clientHeight);
      if (next > 0) setMeasuredEdge(next);
    };
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const targetEdge = Math.max(wide ? 680 : 320, Math.round(measuredEdge * dpr));
  const frame = useLivePreview(
    deviceId && displayId ? { device: deviceId, display: displayId } : undefined,
    mode,
    rotation ?? 0,
    targetEdge,
  );

  return (
    <div className={cn(STAGE_OUTER_CLASS, className)}>
      <div
        ref={boxRef}
        className={cn(
          "relative flex items-center justify-center overflow-hidden border border-border-subtle text-xs text-muted-foreground",
          !round && "rounded-lg",
        )}
        style={stageBoxStyle(size, bg, round)}
      >
        {mode?.mode === "media" && mode.path ? (
          preview.url ? (
            <img
              src={preview.url}
              alt={t("displays.preview")}
              className="size-full select-none"
              style={{ objectFit: objectFitFor(fit) }}
            />
          ) : preview.error ? (
            <div className="flex max-w-full flex-col items-center gap-1.5 px-4 text-center">
              <TriangleAlert className="size-4 shrink-0 text-destructive" />
              <span className="max-w-full break-all font-medium text-foreground">{mediaFileName(mode.path)}</span>
              <span className="max-w-full break-words text-[11px] text-destructive">{mediaErrorText(t, preview)}</span>
            </div>
          ) : (
            <span className="max-w-full break-all px-4 text-center text-[11px] text-text-secondary">
              {mediaFileName(mode.path)}
            </span>
          )
        ) : mode?.mode === "media" ? (
          <span className="px-4 text-center text-[11px]">{t("displays.noMedia")}</span>
        ) : frame ? (
          <img src={frame} alt={t("displays.preview")} className="size-full select-none object-fill" />
        ) : !mode || mode.mode === "off" ? (
          <Power className="size-5 opacity-40" />
        ) : null}
      </div>
    </div>
  );
}

/** 32px mini thumbnail for display list rows. Shares cached ObjectURL with main preview. */
export function DisplayThumbnail({
  info,
  mode,
  rotation,
}: {
  info: Pick<DisplayInfo, "width" | "height" | "shape" | "rotation_offset">;
  mode?: DisplayMode;
  rotation?: number;
}) {
  const size = effectiveSize(info, rotation);
  const mediaPath = mode?.mode === "media" ? mode.path : undefined;
  const fit: FitMode = mode?.mode === "media" ? (mode.fit ?? "cover") : "cover";
  const preview = useMediaPreview(mediaPath);
  const round = info.shape === "circle";
  const bg =
    mode?.mode === "color" ? mode.color : mode?.mode === "canvas" ? (mode.background_color ?? "#000000") : "#000000";

  return (
    <div className="flex size-8 shrink-0 items-center justify-center">
      <div
        className={cn(
          "flex max-h-8 max-w-8 items-center justify-center overflow-hidden border border-border-subtle",
          !round && "rounded-[4px]",
        )}
        style={{
          width: size.width >= size.height ? 32 : Math.max(12, Math.round((32 * size.width) / size.height)),
          height: size.height >= size.width ? 32 : Math.max(12, Math.round((32 * size.height) / size.width)),
          borderRadius: round ? "50%" : undefined,
          background: bg,
        }}
        aria-hidden
      >
        {mode?.mode === "media" && mode.path ? (
          preview.url ? (
            <img
              src={preview.url}
              alt=""
              loading="lazy"
              className="size-full"
              style={{ objectFit: objectFitFor(fit) }}
            />
          ) : (
            <ImageIcon className="size-3 text-muted-foreground/70" />
          )
        ) : mode?.mode === "canvas" ? (
          <Layers className="size-3 text-muted-foreground" />
        ) : !mode || mode.mode === "off" ? (
          <Power className="size-3 text-muted-foreground/50" />
        ) : null}
      </div>
    </div>
  );
}

/** Legacy frame wrapper kept for compatibility if referenced elsewhere. */
export function DisplayPreviewFrame({
  deviceId,
  info,
  state,
  className,
}: {
  deviceId?: string;
  info: DisplayInfo;
  state?: DisplayState;
  className?: string;
}) {
  return (
    <DisplayStagePreview
      info={info}
      mode={state?.mode}
      rotation={state?.rotation}
      deviceId={deviceId}
      displayId={info.id}
      className={className}
    />
  );
}

/** Little diagram of how the image sits inside the screen for each fit mode. */
export function FitGlyph({ fit }: { fit: FitMode }) {
  return (
    <span className="relative flex h-6 w-9 items-center justify-center overflow-hidden rounded-sm border border-foreground/30 bg-black">
      <span
        className={cn(
          "bg-primary/70",
          fit === "cover" && "h-8 w-11 shrink-0 rounded-none",
          fit === "contain" && "h-3 w-5 rounded-[2px]",
          fit === "stretch" && "size-full rounded-none bg-primary/50",
        )}
      />
    </span>
  );
}

export const VIDEO_EXTENSIONS = ["mp4", "mov", "wmv", "avi", "mkv"];

export async function pickMediaFile(title?: string, extensions: string[] = DISPLAY_EXTENSIONS): Promise<string | null> {
  const chosen = await open({
    multiple: false,
    directory: false,
    title: title ?? tr("displays.pickTitle"),
    filters: [{ name: tr("displays.pickFilter"), extensions }],
  });
  return typeof chosen === "string" ? chosen : null;
}

export async function pickCanvasAsset(title?: string, extensions?: string[]): Promise<string | null> {
  const chosen = await pickMediaFile(title, extensions);
  if (!chosen) return null;
  // Videos are referenced in place (large, transcoded by the runtime), images are copied into assets.
  if (VIDEO_EXTENSIONS.includes(chosen.split(".").pop()?.toLowerCase() ?? "")) return chosen;
  return importCanvasAsset(chosen);
}

/** Drop target + file dialog. Uses Tauri's webview drag-drop (gives real file paths). */
export function MediaPicker({
  path,
  disabled,
  importAsset = false,
  onPick,
}: {
  path: string;
  disabled?: boolean;
  /** Copy picked file immediately into `canvases/assets` and store only the managed relative asset path. */
  importAsset?: boolean;
  onPick: (p: string) => void;
}) {
  const { t } = useTranslation();
  const box = useRef<HTMLDivElement>(null);
  const [hover, setHover] = useState(false);
  const [dimensions, setDimensions] = useState<{ path: string; w: number; h: number } | null>(null);
  const pickRef = useRef(onPick);
  useEffect(() => {
    pickRef.current = onPick;
  });
  const importRef = useRef(importAsset);
  useEffect(() => {
    importRef.current = importAsset;
  });
  const preview = useMediaPreview(path || undefined);
  const missing = Boolean(path) && preview.errorCode === "missing";

  const commitRef = useRef(async (raw: string) => {
    const resolved = importRef.current ? await importCanvasAsset(raw) : raw;
    pickRef.current(resolved);
  });
  useEffect(() => {
    commitRef.current = async (raw: string) => {
      const resolved = importRef.current ? await importCanvasAsset(raw) : raw;
      pickRef.current(resolved);
    };
  });

  useEffect(() => {
    if (disabled) return;
    let off: (() => void) | undefined;
    let dead = false;
    const inside = (pos: { x: number; y: number }) => {
      const r = box.current?.getBoundingClientRect();
      if (!r) return false;
      const x = pos.x / window.devicePixelRatio;
      const y = pos.y / window.devicePixelRatio;
      return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
    };
    try {
      getCurrentWebview()
        .onDragDropEvent((e) => {
          const p = e.payload;
          if (p.type === "leave") setHover(false);
          else if (p.type === "over" || p.type === "enter") setHover(inside(p.position));
          else if (p.type === "drop") {
            setHover(false);
            if (!inside(p.position)) return;
            const f = p.paths.find(isSupportedMedia);
            if (f) {
              void commitRef.current(f).catch((err) => notify.error(errorMessage(err)));
            } else {
              notify.error(tr("displays.unsupportedFile"));
            }
          }
        })
        .then((u) => (dead ? u() : (off = u)))
        .catch(() => {});
    } catch {
      /* not running inside Tauri */
    }
    return () => {
      dead = true;
      off?.();
    };
  }, [disabled]);

  const pick = async () => {
    if (disabled) return;
    try {
      const chosen = await pickMediaFile(t("displays.pickTitle"));
      if (chosen) await commitRef.current(chosen);
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  const pixelSize = dimensions && dimensions.path === path ? `${dimensions.w} × ${dimensions.h}` : null;

  return (
    <div
      ref={box}
      className={cn(
        "flex flex-wrap items-center gap-3 rounded-lg border border-dashed border-border-subtle px-3 py-2 transition-colors",
        hover ? "border-ring bg-popover" : "bg-card/60",
        missing && "border-destructive/60 bg-destructive/5",
        disabled && "opacity-50",
      )}
    >
      <span className="flex size-8 shrink-0 items-center justify-center overflow-hidden rounded-md bg-muted text-muted-foreground">
        {missing ? (
          <TriangleAlert className="size-4 text-destructive" />
        ) : preview.url ? (
          <img
            src={preview.url}
            alt=""
            className="size-full object-cover"
            onLoad={(e) => {
              const { naturalWidth, naturalHeight } = e.currentTarget;
              if (naturalWidth > 0 && naturalHeight > 0) {
                setDimensions({ path, w: naturalWidth, h: naturalHeight });
              }
            }}
          />
        ) : path ? (
          <FileImage className="size-4" />
        ) : (
          <ImageIcon className="size-4" />
        )}
      </span>
      <div className="min-w-0 flex-1">
        {path ? (
          <div className="flex flex-col gap-0.5">
            <p className="truncate text-xs font-medium" title={mediaFileName(path)}>
              {mediaFileName(path)}
            </p>
            {pixelSize && <p className="font-mono text-[11px] text-muted-foreground">{pixelSize}</p>}
            {missing && <p className="break-words text-[11px] text-destructive">{t("displays.fileMissing")}</p>}
          </div>
        ) : (
          <p className="text-xs text-muted-foreground">{t("displays.noMedia")}</p>
        )}
      </div>
      <Button variant="outline" size="sm" className="shrink-0" disabled={disabled} onClick={() => void pick()}>
        {path ? t("displays.changeFile") : t("displays.chooseFile")}
      </Button>
    </div>
  );
}
