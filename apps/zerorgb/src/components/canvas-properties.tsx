import { useState } from "react";
import {
  AlignCenter,
  AlignLeft,
  AlignRight,
  ChevronDown,
  ChevronRight,
  Code2,
  Download,
  Lock,
  Unlock,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { ColorField } from "@/components/color-field";
import { clampLayerToScreen, MIN_LAYER_SIZE, snapRotation } from "@/lib/canvas-geometry";
import { UNIT_TEXT } from "@/lib/sensor-units";
import { HtmlParamsForm } from "@/components/html-params-form";
import { HtmlEngineBanner } from "@/components/html-engine-banner";
import { ValueSlider } from "@/components/value-slider";
import { Input } from "@/components/ui/input";
import { Segmented } from "@/components/ui/segmented";
import { Switch } from "@/components/ui/switch";
import { Button } from "@/components/ui/button";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { DISPLAY_FITS, MediaPicker } from "@/lib/display-utils";
import type { HtmlEngineProgress, HtmlEngineStatus, HtmlWidgetSummary } from "@/lib/html-widgets";
import type {
  BarStyle,
  CanvasLayer,
  ClockFormat,
  DateFormat,
  FitMode,
  FontFamily,
  Paint,
  ParamValue,
  RingStyle,
  SystemSensorInfo,
  TextAlign,
  TextStyle,
  ValueSource,
} from "@/types/api";

interface CanvasPropertiesProps {
  layer: CanvasLayer | null;
  screenWidth: number;
  screenHeight: number;
  screenRound?: boolean;
  sensors: SystemSensorInfo[];
  disabled?: boolean;
  onUpdateLayer: (id: string, patch: Partial<CanvasLayer>) => void;
  onUpdateKind: (id: string, updater: (k: CanvasLayer["kind"]) => CanvasLayer["kind"]) => void;
  /** Open the code editor on an HTML widget. */
  onEditCode?: (widgetId: string) => void;
  /** Export an HTML widget as a `.zip` package. */
  onExportWidget?: (widgetId: string) => void;
  /** Installed and built-in HTML widgets. */
  htmlWidgets: HtmlWidgetSummary[];
  engineStatus?: HtmlEngineStatus | null;
  engineDownloading?: boolean;
  engineProgress?: HtmlEngineProgress | null;
  onDownloadEngine?: () => void;
}

function Section({
  title,
  defaultOpen = true,
  children,
}: {
  title: string;
  defaultOpen?: boolean;
  children: React.ReactNode;
}) {
  const [open, setOpen] = useState(defaultOpen);
  return (
    <div className="border-b border-border pb-2.5 last:border-b-0">
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        className="flex w-full items-center justify-between py-1 text-left text-xs font-medium text-foreground"
      >
        <span>{title}</span>
        {open ? (
          <ChevronDown className="size-3.5 text-muted-foreground" />
        ) : (
          <ChevronRight className="size-3.5 text-muted-foreground" />
        )}
      </button>
      {open && <div className="mt-1.5 flex flex-col gap-2">{children}</div>}
    </div>
  );
}

function sensorGroup(key: string): string {
  const lower = key.toLowerCase();
  if (lower.includes("cpu")) return "CPU";
  if (lower.includes("gpu")) return "GPU";
  if (lower.includes("ram") || lower.includes("mem")) return "RAM";
  return "System";
}

function defaultMaxForSensor(s: SystemSensorInfo | undefined): number {
  if (!s) return 100;
  if (s.unit === "percent" || s.unit === "celsius") return 100;
  if (s.unit === "rpm") return Math.max(3000, Math.ceil(s.value / 500) * 500);
  if (s.unit === "mhz") return Math.max(6000, Math.ceil(s.value / 500) * 500);
  if (s.unit === "watts") return Math.max(400, Math.ceil(s.value / 50) * 50);
  return Math.max(100, Math.ceil(s.value * 1.5));
}

function GroupedSensorSelect({
  value,
  sensors,
  disabled,
  onChange,
}: {
  value: string;
  sensors: SystemSensorInfo[];
  disabled?: boolean;
  onChange: (key: string, info?: SystemSensorInfo) => void;
}) {
  const groups = new Map<string, SystemSensorInfo[]>();
  for (const s of sensors) {
    const g = sensorGroup(s.key);
    const list = groups.get(g) ?? [];
    list.push(s);
    groups.set(g, list);
  }
  const hasCurrent = sensors.some((s) => s.key === value);

  return (
    <select
      disabled={disabled}
      value={value}
      onChange={(e) => {
        const next = e.target.value;
        onChange(
          next,
          sensors.find((s) => s.key === next),
        );
      }}
      className="h-8 w-full rounded-md border border-border bg-card px-2 font-mono text-xs text-foreground outline-none focus:ring-2 focus:ring-ring"
    >
      {!hasCurrent && value && <option value={value}>{value}</option>}
      {[...groups.entries()].map(([group, list]) => (
        <optgroup key={group} label={group}>
          {list.map((s) => {
            const unit = UNIT_TEXT[s.unit];
            return (
              <option key={s.key} value={s.key}>
                {s.label} ({Math.round(s.value)}
                {unit ? ` ${unit}` : ""})
              </option>
            );
          })}
        </optgroup>
      ))}
    </select>
  );
}

function TextStyleControls({ text, onChange }: { text: TextStyle | undefined; onChange: (next: TextStyle) => void }) {
  const { t } = useTranslation();
  const font = text?.font ?? "sans";
  const bold = text?.bold ?? true;
  const color = text?.color ?? "#ffffff";
  return (
    <div className="flex flex-col gap-2">
      <div className="grid grid-cols-[1fr_auto] gap-2">
        <select
          value={font}
          aria-label={t("displays.canvas.fontFamily")}
          onChange={(e) => onChange({ font: e.target.value as FontFamily, bold, color })}
          className="h-7 rounded-md border border-border bg-card px-2 text-xs text-foreground outline-none focus:ring-2 focus:ring-ring"
        >
          <option value="sans">{t("displays.canvas.fonts.sans")}</option>
          <option value="condensed">{t("displays.canvas.fonts.condensed")}</option>
          <option value="mono">{t("displays.canvas.fonts.mono")}</option>
          <option value="serif">{t("displays.canvas.fonts.serif")}</option>
        </select>
        <button
          type="button"
          onClick={() => onChange({ font, bold: !bold, color })}
          className={`h-7 rounded-md border px-2.5 text-xs font-bold ${
            bold ? "border-ring bg-popover text-foreground" : "border-border bg-card text-muted-foreground"
          }`}
          title={t("displays.canvas.bold")}
        >
          B
        </button>
      </div>
      <div className="flex items-center justify-between">
        <span className="text-[11px] text-text-secondary">{t("displays.canvas.textColor")}</span>
        <ColorField
          label={t("displays.canvas.textColor")}
          value={color}
          onChange={(c) => onChange({ font, bold, color: c })}
        />
      </div>
    </div>
  );
}

function PaintControls({
  fill,
  track,
  onChangeFill,
  onChangeTrack,
}: {
  fill: Paint;
  track: string;
  onChangeFill: (next: Paint) => void;
  onChangeTrack: (next: string) => void;
}) {
  const { t } = useTranslation();
  const isGrad = fill.type === "gradient";
  return (
    <div className="flex flex-col gap-2">
      <Segmented<"solid" | "gradient">
        ariaLabel={t("displays.canvas.fillType")}
        value={fill.type}
        onChange={(mode) => {
          if (mode === "solid") {
            onChangeFill({ type: "solid", color: fill.type === "gradient" ? fill.from : fill.color });
          } else {
            const c = fill.type === "solid" ? fill.color : fill.from;
            onChangeFill({ type: "gradient", from: c, to: "#7c3aed" });
          }
        }}
        options={[
          { value: "solid", label: t("displays.canvas.solid") },
          { value: "gradient", label: t("displays.canvas.gradient") },
        ]}
      />
      <div className="flex flex-wrap items-center justify-between gap-2">
        {isGrad ? (
          <>
            <ColorField
              label={t("displays.canvas.gradientFrom")}
              value={fill.from}
              onChange={(from) => onChangeFill({ type: "gradient", from, to: fill.to })}
            />
            <ColorField
              label={t("displays.canvas.gradientTo")}
              value={fill.to}
              onChange={(to) => onChangeFill({ type: "gradient", from: fill.from, to })}
            />
          </>
        ) : (
          <ColorField
            label={t("displays.canvas.fillColor")}
            value={fill.color}
            onChange={(color) => onChangeFill({ type: "solid", color })}
          />
        )}
        <ColorField label={t("displays.canvas.trackColor")} value={track} onChange={onChangeTrack} />
      </div>
    </div>
  );
}

export function CanvasProperties({
  layer,
  screenWidth,
  screenHeight,
  screenRound = false,
  sensors,
  disabled,
  onUpdateLayer,
  onUpdateKind,
  onEditCode,
  onExportWidget,
  htmlWidgets,
  engineStatus,
  engineDownloading,
  engineProgress,
  onDownloadEngine,
}: CanvasPropertiesProps) {
  const { t } = useTranslation();
  const [sizeBase, setSizeBase] = useState<{ id: string; w: number; h: number } | null>(null);
  if (!layer) {
    return <p className="py-6 text-center text-xs text-muted-foreground">{t("displays.canvas.selectLayerHint")}</p>;
  }

  const kind = layer.kind;
  const locked = Boolean(layer.locked);
  const inputDisabled = disabled || locked;
  const hasSource = kind.type === "ring" || kind.type === "bar" || kind.type === "value" || kind.type === "sensor";

  const base = sizeBase?.id === layer.id ? sizeBase : { id: layer.id, w: layer.w, h: layer.h };
  const pct = Math.max(10, Math.min(400, Math.round((layer.w / Math.max(1, base.w)) * 100)));

  const updateGeometry = (patch: Partial<Pick<CanvasLayer, "x" | "y" | "w" | "h" | "rotation">>) => {
    const nextRot = patch.rotation ?? layer.rotation ?? 0;
    const clamped = clampLayerToScreen(
      {
        x: patch.x ?? layer.x,
        y: patch.y ?? layer.y,
        w: patch.w ?? layer.w,
        h: patch.h ?? layer.h,
        rotation: nextRot,
      },
      screenWidth,
      screenHeight,
      MIN_LAYER_SIZE,
      screenRound,
    );
    onUpdateLayer(layer.id, {
      ...clamped,
      ...(patch.rotation !== undefined ? { rotation: nextRot } : {}),
    });
  };

  const updateSource = (patch: Partial<ValueSource>) => {
    onUpdateKind(layer.id, (k) => {
      if (k.type === "ring" || k.type === "bar" || k.type === "value") {
        return { ...k, source: { ...k.source, ...patch } };
      }
      return k;
    });
  };

  const activeHtmlWidget = kind.type === "html" ? htmlWidgets.find((x) => x.manifest.id === kind.widget) : undefined;

  return (
    <div className="flex flex-col gap-2">
      {locked && (
        <div className="flex items-center justify-between gap-2 rounded-md border border-border bg-muted/40 px-2.5 py-1.5 text-xs">
          <span className="flex items-center gap-1.5 text-muted-foreground">
            <Lock className="size-3.5" />
            {t("displays.canvas.layerLocked")}
          </span>
          <Button
            type="button"
            variant="outline"
            size="sm"
            className="h-6 text-[11px]"
            disabled={disabled}
            onClick={() => onUpdateLayer(layer.id, { locked: false })}
          >
            <Unlock className="mr-1 size-3" />
            {t("displays.canvas.unlock")}
          </Button>
        </div>
      )}

      {kind.type === "html" && (
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border bg-card/70 px-2.5 py-2">
          <div className="min-w-0 flex-1">
            <div className="truncate text-xs font-medium text-foreground">
              {activeHtmlWidget?.manifest.name ?? kind.widget}
            </div>
            <div className="truncate font-mono text-[10px] text-muted-foreground">{kind.widget}</div>
          </div>
          <div className="flex items-center gap-1.5">
            {onEditCode && (
              <Button
                type="button"
                variant="default"
                size="sm"
                className="h-7 text-xs"
                disabled={disabled}
                onClick={() => onEditCode(kind.widget)}
              >
                <Code2 className="mr-1 size-3.5" />
                {t("displays.html.editCode")}
              </Button>
            )}
            {onExportWidget && (
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="h-7 px-2 text-xs"
                disabled={disabled}
                title={t("displays.html.exportZip")}
                onClick={() => onExportWidget(kind.widget)}
              >
                <Download className="size-3.5" />
              </Button>
            )}
          </div>
        </div>
      )}
      <fieldset disabled={inputDisabled} className="contents">
        {hasSource && (
          <Section title={t("displays.canvas.sectionSource")}>
            <GroupedSensorSelect
              value={kind.type === "sensor" ? kind.sensor : kind.source.sensor}
              sensors={sensors}
              disabled={inputDisabled}
              onChange={(key, info) => {
                if (kind.type === "sensor") {
                  onUpdateKind(layer.id, (k) => (k.type === "sensor" ? { ...k, sensor: key } : k));
                } else {
                  updateSource({ sensor: key, min: 0, max: defaultMaxForSensor(info) });
                }
              }}
            />
            {kind.type !== "sensor" && (
              <label className="flex items-center justify-between gap-2 text-[11px] text-text-secondary">
                <span>{t("displays.canvas.autoScale")}</span>
                <Switch
                  checked={kind.source.auto_scale ?? false}
                  disabled={inputDisabled}
                  onCheckedChange={(on) => updateSource({ auto_scale: on })}
                />
              </label>
            )}
            {kind.type !== "sensor" && (
              <div className="grid grid-cols-3 gap-1.5">
                <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
                  <span>{t("displays.min")}</span>
                  <Input
                    type="number"
                    className="h-7 font-mono text-xs"
                    value={kind.source.min ?? 0}
                    onChange={(e) => updateSource({ min: Number(e.target.value) || 0 })}
                  />
                </div>
                <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
                  <span>{t("displays.max")}</span>
                  <Input
                    type="number"
                    className="h-7 font-mono text-xs"
                    value={kind.source.max ?? 100}
                    onChange={(e) => updateSource({ max: Number(e.target.value) || 100 })}
                  />
                </div>
                <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
                  <span>{t("displays.canvas.decimals")}</span>
                  <Input
                    type="number"
                    min={0}
                    max={2}
                    className="h-7 font-mono text-xs"
                    value={kind.source.decimals ?? 0}
                    onChange={(e) => updateSource({ decimals: Math.max(0, Math.min(2, Number(e.target.value) || 0)) })}
                  />
                </div>
              </div>
            )}
          </Section>
        )}

        <Section title={t("displays.canvas.sectionAppearance")}>
          {kind.type === "image" && (
            <>
              <MediaPicker
                path={kind.path}
                disabled={inputDisabled}
                importAsset
                onPick={(p) => onUpdateKind(layer.id, (k) => (k.type === "image" ? { ...k, path: p } : k))}
              />
              <Segmented<FitMode>
                ariaLabel={t("displays.fit")}
                size="sm"
                className="max-w-full flex-wrap"
                value={kind.fit ?? "cover"}
                onChange={(fit) => onUpdateKind(layer.id, (k) => (k.type === "image" ? { ...k, fit } : k))}
                options={DISPLAY_FITS.map((f) => ({ value: f.value, label: t(`displays.${f.key}`) }))}
              />
            </>
          )}

          {kind.type === "text" && (
            <>
              <Input
                className="h-7 text-xs"
                value={kind.text}
                aria-label={t("displays.canvas.textContent")}
                onChange={(e) =>
                  onUpdateKind(layer.id, (k) => (k.type === "text" ? { ...k, text: e.target.value } : k))
                }
              />
              <div className="grid grid-cols-2 gap-2">
                <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
                  <span>{t("displays.canvas.fontSize")}</span>
                  <Input
                    type="number"
                    min={6}
                    max={400}
                    className="h-7 font-mono text-xs"
                    value={Math.round(kind.font_size ?? 24)}
                    onChange={(e) =>
                      onUpdateKind(layer.id, (k) =>
                        k.type === "text" ? { ...k, font_size: Math.max(6, Number(e.target.value) || 24) } : k,
                      )
                    }
                  />
                </div>
                <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
                  <span>{t("displays.canvas.textColor")}</span>
                  <ColorField
                    label={t("displays.canvas.textColor")}
                    value={kind.color ?? "#ffffff"}
                    onChange={(color) => onUpdateKind(layer.id, (k) => (k.type === "text" ? { ...k, color } : k))}
                  />
                </div>
              </div>
              <Segmented<TextAlign>
                ariaLabel={t("displays.canvas.align")}
                value={kind.align ?? "center"}
                onChange={(align) => onUpdateKind(layer.id, (k) => (k.type === "text" ? { ...k, align } : k))}
                options={[
                  { value: "left", label: "", icon: <AlignLeft /> },
                  { value: "center", label: "", icon: <AlignCenter /> },
                  { value: "right", label: "", icon: <AlignRight /> },
                ]}
              />
            </>
          )}

          {kind.type === "sensor" && (
            <>
              <div className="grid grid-cols-2 gap-2">
                <Input
                  className="h-7 font-mono text-xs"
                  placeholder="{value}{unit}"
                  value={kind.format ?? ""}
                  aria-label={t("displays.canvas.format")}
                  onChange={(e) =>
                    onUpdateKind(layer.id, (k) => (k.type === "sensor" ? { ...k, format: e.target.value || null } : k))
                  }
                />
                <Input
                  className="h-7 font-mono text-xs"
                  placeholder="℃"
                  value={kind.unit ?? ""}
                  aria-label={t("displays.canvas.unit")}
                  onChange={(e) =>
                    onUpdateKind(layer.id, (k) => (k.type === "sensor" ? { ...k, unit: e.target.value || null } : k))
                  }
                />
              </div>
              <div className="grid grid-cols-2 gap-2">
                <Input
                  type="number"
                  min={6}
                  max={400}
                  className="h-7 font-mono text-xs"
                  value={Math.round(kind.font_size ?? 24)}
                  aria-label={t("displays.canvas.fontSize")}
                  onChange={(e) =>
                    onUpdateKind(layer.id, (k) =>
                      k.type === "sensor" ? { ...k, font_size: Math.max(6, Number(e.target.value) || 24) } : k,
                    )
                  }
                />
                <ColorField
                  label={t("displays.canvas.textColor")}
                  value={kind.color ?? "#ffffff"}
                  onChange={(color) => onUpdateKind(layer.id, (k) => (k.type === "sensor" ? { ...k, color } : k))}
                />
              </div>
            </>
          )}

          {(kind.type === "ring" || kind.type === "bar" || kind.type === "value") && (
            <div className="grid grid-cols-2 gap-2">
              <Input
                className="h-7 text-xs"
                placeholder={t("displays.gaugeLabelPlaceholder")}
                value={kind.label ?? ""}
                aria-label={t("displays.gaugeLabel")}
                onChange={(e) =>
                  onUpdateKind(layer.id, (k) =>
                    k.type === "ring" || k.type === "bar" || k.type === "value"
                      ? { ...k, label: e.target.value || null }
                      : k,
                  )
                }
              />
              <Input
                className="h-7 text-xs"
                placeholder={t("displays.canvas.unit")}
                value={kind.unit ?? ""}
                aria-label={t("displays.canvas.unit")}
                onChange={(e) =>
                  onUpdateKind(layer.id, (k) =>
                    k.type === "ring" || k.type === "bar" || k.type === "value"
                      ? { ...k, unit: e.target.value || null }
                      : k,
                  )
                }
              />
            </div>
          )}

          {(kind.type === "ring" || kind.type === "bar" || kind.type === "value" || kind.type === "clock") && (
            <label className="flex items-center justify-between gap-2 text-[11px] text-text-secondary">
              <span>{t("displays.canvas.card")}</span>
              <Switch
                checked={kind.card ?? false}
                disabled={inputDisabled}
                onCheckedChange={(on) =>
                  onUpdateKind(layer.id, (k) =>
                    k.type === "ring" || k.type === "bar" || k.type === "value" || k.type === "clock"
                      ? { ...k, card: on }
                      : k,
                  )
                }
              />
            </label>
          )}

          {kind.type === "ring" && (
            <>
              <Segmented<RingStyle>
                ariaLabel={t("displays.canvas.widgetStyle")}
                size="sm"
                className="max-w-full flex-wrap"
                value={kind.style ?? "full"}
                onChange={(style) => onUpdateKind(layer.id, (k) => (k.type === "ring" ? { ...k, style } : k))}
                options={[
                  { value: "full", label: t("displays.canvas.ringFull") },
                  { value: "arc", label: t("displays.canvas.ringArc") },
                  { value: "minimal", label: t("displays.canvas.ringMinimal") },
                ]}
              />
              <PaintControls
                fill={kind.fill}
                track={kind.track}
                onChangeFill={(fill) => onUpdateKind(layer.id, (k) => (k.type === "ring" ? { ...k, fill } : k))}
                onChangeTrack={(track) => onUpdateKind(layer.id, (k) => (k.type === "ring" ? { ...k, track } : k))}
              />
              <ValueSlider
                label={t("displays.canvas.thickness")}
                value={Math.round((kind.thickness ?? 0.14) * 100)}
                min={4}
                max={30}
                onChange={(v) => onUpdateKind(layer.id, (k) => (k.type === "ring" ? { ...k, thickness: v / 100 } : k))}
              />
              <TextStyleControls
                text={kind.text}
                onChange={(text) => onUpdateKind(layer.id, (k) => (k.type === "ring" ? { ...k, text } : k))}
              />
            </>
          )}

          {kind.type === "bar" && (
            <>
              <Segmented<BarStyle>
                ariaLabel={t("displays.canvas.widgetStyle")}
                size="sm"
                className="max-w-full flex-wrap"
                value={kind.style ?? "stacked"}
                onChange={(style) => onUpdateKind(layer.id, (k) => (k.type === "bar" ? { ...k, style } : k))}
                options={[
                  { value: "stacked", label: t("displays.canvas.barStacked") },
                  { value: "inline", label: t("displays.canvas.barInline") },
                ]}
              />
              <PaintControls
                fill={kind.fill}
                track={kind.track}
                onChangeFill={(fill) => onUpdateKind(layer.id, (k) => (k.type === "bar" ? { ...k, fill } : k))}
                onChangeTrack={(track) => onUpdateKind(layer.id, (k) => (k.type === "bar" ? { ...k, track } : k))}
              />
              <TextStyleControls
                text={kind.text}
                onChange={(text) => onUpdateKind(layer.id, (k) => (k.type === "bar" ? { ...k, text } : k))}
              />
            </>
          )}

          {kind.type === "value" && (
            <>
              <div className="flex items-center justify-between">
                <span className="text-[11px] text-text-secondary">{t("displays.accent")}</span>
                <ColorField
                  label={t("displays.accent")}
                  value={kind.accent ?? "#00e5ff"}
                  onChange={(accent) => onUpdateKind(layer.id, (k) => (k.type === "value" ? { ...k, accent } : k))}
                />
              </div>
              <TextStyleControls
                text={kind.text}
                onChange={(text) => onUpdateKind(layer.id, (k) => (k.type === "value" ? { ...k, text } : k))}
              />
            </>
          )}

          {kind.type === "clock" && (
            <>
              <Segmented<ClockFormat>
                ariaLabel={t("displays.canvas.clockFormat")}
                size="sm"
                className="max-w-full flex-wrap"
                value={kind.format ?? "hh_mm"}
                onChange={(format) => onUpdateKind(layer.id, (k) => (k.type === "clock" ? { ...k, format } : k))}
                options={[
                  { value: "hh_mm", label: "HH:MM" },
                  { value: "hh_mm_ss", label: "HH:MM:SS" },
                  { value: "h12_mm", label: "12H" },
                ]}
              />
              <TextStyleControls
                text={kind.text}
                onChange={(text) => onUpdateKind(layer.id, (k) => (k.type === "clock" ? { ...k, text } : k))}
              />
            </>
          )}

          {kind.type === "date" && (
            <>
              <select
                value={kind.format ?? "iso"}
                aria-label={t("displays.canvas.dateFormat")}
                onChange={(e) =>
                  onUpdateKind(layer.id, (k) =>
                    k.type === "date" ? { ...k, format: e.target.value as DateFormat } : k,
                  )
                }
                className="h-7 rounded-md border border-border bg-card px-2 text-xs text-foreground outline-none focus:ring-2 focus:ring-ring"
              >
                <option value="iso">2026-12-18</option>
                <option value="dots">2026.12.18</option>
                <option value="weekday">FRI</option>
                <option value="long">FRI 2026-12-18</option>
              </select>
              <TextStyleControls
                text={kind.text}
                onChange={(text) => onUpdateKind(layer.id, (k) => (k.type === "date" ? { ...k, text } : k))}
              />
            </>
          )}
        </Section>

        {kind.type === "html" && (
          <Section title={t("displays.html.title")}>
            {onDownloadEngine && (
              <HtmlEngineBanner
                status={engineStatus ?? null}
                downloading={Boolean(engineDownloading)}
                progress={engineProgress ?? null}
                onDownload={onDownloadEngine}
              />
            )}
            <div className="flex flex-col gap-1.5">
              <span className="text-[11px] text-text-secondary">{t("displays.html.widget")}</span>
              <Select
                value={kind.widget}
                disabled={inputDisabled}
                onValueChange={(nextId) => {
                  if (!nextId) return;
                  const found = htmlWidgets.find((x) => x.manifest.id === nextId);
                  const defaults: Record<string, ParamValue> = {};
                  for (const p of found?.manifest.params ?? []) defaults[p.key] = p.default;
                  onUpdateKind(layer.id, () => ({ type: "html", widget: nextId, params: defaults }));
                }}
              >
                <SelectTrigger className="h-8 text-xs">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {htmlWidgets.map((item) => (
                    <SelectItem key={item.manifest.id} value={item.manifest.id} className="text-xs">
                      {item.manifest.name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
            {activeHtmlWidget && (
              <HtmlParamsForm
                manifest={activeHtmlWidget.manifest}
                values={kind.params ?? {}}
                hasAnimations={activeHtmlWidget.has_animations}
                disabled={inputDisabled}
                onChange={(nextParams) =>
                  onUpdateKind(layer.id, (cur) => (cur.type === "html" ? { ...cur, params: nextParams } : cur))
                }
              />
            )}
          </Section>
        )}

        <Section title={t("displays.canvas.sectionPosition")}>
          <div className="grid grid-cols-2 gap-2">
            <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
              <span>X</span>
              <Input
                aria-label="X"
                type="number"
                disabled={inputDisabled}
                className="h-7 font-mono text-xs"
                value={Math.round(layer.x)}
                onChange={(e) => updateGeometry({ x: Number(e.target.value) || 0 })}
              />
            </div>
            <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
              <span>Y</span>
              <Input
                aria-label="Y"
                type="number"
                disabled={inputDisabled}
                className="h-7 font-mono text-xs"
                value={Math.round(layer.y)}
                onChange={(e) => updateGeometry({ y: Number(e.target.value) || 0 })}
              />
            </div>
            <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
              <span>{t("displays.canvas.width")}</span>
              <Input
                aria-label={t("displays.canvas.width")}
                type="number"
                min={MIN_LAYER_SIZE}
                max={screenWidth}
                disabled={inputDisabled}
                className="h-7 font-mono text-xs"
                value={Math.round(layer.w)}
                onChange={(e) => {
                  setSizeBase(null);
                  updateGeometry({ w: Math.max(MIN_LAYER_SIZE, Number(e.target.value) || MIN_LAYER_SIZE) });
                }}
              />
            </div>
            <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
              <span>{t("displays.canvas.height")}</span>
              <Input
                aria-label={t("displays.canvas.height")}
                type="number"
                min={MIN_LAYER_SIZE}
                max={screenHeight}
                disabled={inputDisabled}
                className="h-7 font-mono text-xs"
                value={Math.round(layer.h)}
                onChange={(e) => {
                  setSizeBase(null);
                  updateGeometry({ h: Math.max(MIN_LAYER_SIZE, Number(e.target.value) || MIN_LAYER_SIZE) });
                }}
              />
            </div>
          </div>

          <ValueSlider
            label={t("displays.canvas.sizePercent")}
            value={pct}
            min={25}
            max={250}
            disabled={inputDisabled}
            onChange={(nextPct) => {
              if (sizeBase?.id !== layer.id) {
                setSizeBase({ id: layer.id, w: layer.w, h: layer.h });
              }
              const ref = sizeBase?.id === layer.id ? sizeBase : { w: layer.w, h: layer.h };
              const nw = Math.max(MIN_LAYER_SIZE, Math.round((ref.w * nextPct) / 100));
              const nh = Math.max(MIN_LAYER_SIZE, Math.round((ref.h * nextPct) / 100));
              const cx = layer.x + layer.w / 2;
              const cy = layer.y + layer.h / 2;
              updateGeometry({
                x: Math.round(cx - nw / 2),
                y: Math.round(cy - nh / 2),
                w: nw,
                h: nh,
              });
            }}
          />

          <ValueSlider
            label={t("displays.canvas.opacity")}
            value={Math.round((layer.opacity ?? 1) * 100)}
            min={0}
            max={100}
            disabled={inputDisabled}
            onChange={(v) => onUpdateLayer(layer.id, { opacity: v / 100 })}
          />

          <div className="flex flex-col gap-1 text-[11px] text-text-secondary">
            <div className="flex items-center justify-between">
              <span>{t("displays.canvas.rotation")}</span>
              <span className="text-[10px] text-muted-foreground">{t("displays.canvas.rotationSnapHint")}</span>
            </div>
            <Input
              aria-label={t("displays.canvas.rotation")}
              type="number"
              min={-180}
              max={180}
              disabled={inputDisabled}
              className="h-7 font-mono text-xs"
              value={Math.round(layer.rotation ?? 0)}
              onKeyDown={(e) => {
                if ((e.key === "ArrowUp" || e.key === "ArrowDown") && e.shiftKey) {
                  e.preventDefault();
                  const dir = e.key === "ArrowUp" ? 1 : -1;
                  const next = snapRotation((layer.rotation ?? 0) + dir * 15, true);
                  updateGeometry({ rotation: next });
                }
              }}
              onChange={(e) => {
                const raw = Number(e.target.value) || 0;
                updateGeometry({ rotation: snapRotation(raw, false) });
              }}
            />
          </div>
        </Section>
      </fieldset>
    </div>
  );
}
