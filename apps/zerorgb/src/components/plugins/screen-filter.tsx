import { Search, Upload } from "lucide-react";
import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { templateFits } from "@/lib/design-templates";
import { useAppStore } from "@/store/app-store";
import type { DesignTarget, StoreWidgetSize } from "@/types/api";

export type ShapeFilter = "all" | "wide" | "square" | "round" | "portrait";

export interface ScreenSizeOption {
  key: string;
  label: string;
  width: number;
  height: number;
  round: boolean;
}

const COMMON_SIZES: ScreenSizeOption[] = [
  { key: "1920x480", label: "1920 × 480", width: 1920, height: 480, round: false },
  { key: "400x400r", label: "400 × 400 (round)", width: 400, height: 400, round: true },
  { key: "320x320", label: "320 × 320", width: 320, height: 320, round: false },
];

export function useScreenSizeOptions(): ScreenSizeOption[] {
  const devices = useAppStore((s) => s.devices);
  return useMemo(() => {
    const out: ScreenSizeOption[] = [];
    const seen = new Set<string>();
    for (const d of devices) {
      for (const disp of d.info.displays ?? []) {
        const round = disp.shape === "circle";
        const key = `${disp.width}x${disp.height}${round ? "r" : ""}`;
        if (seen.has(key)) continue;
        seen.add(key);
        out.push({
          key,
          label: `${disp.name} (${disp.width} × ${disp.height}${round ? " ○" : ""})`,
          width: disp.width,
          height: disp.height,
          round,
        });
      }
    }
    for (const preset of COMMON_SIZES) {
      if (!seen.has(preset.key)) {
        seen.add(preset.key);
        out.push(preset);
      }
    }
    return out;
  }, [devices]);
}

export function widgetMatchesFilter(
  w: {
    default_size: StoreWidgetSize;
    min_size?: StoreWidgetSize | null;
    aspect?: number | null;
    tags: string[];
  },
  shape: ShapeFilter,
  screen: ScreenSizeOption | null,
): boolean {
  const minW = w.min_size?.w ?? w.default_size.w;
  const minH = w.min_size?.h ?? w.default_size.h;
  if (screen && (minW > screen.width || minH > screen.height)) {
    return false;
  }
  const shapeToCheck: ShapeFilter =
    shape !== "all"
      ? shape
      : screen
        ? screen.round
          ? "round"
          : screen.width === screen.height
            ? "square"
            : screen.width > screen.height * 2
              ? "wide"
              : screen.height > screen.width
                ? "portrait"
                : "all"
        : "all";

  switch (shapeToCheck) {
    case "all":
      return true;
    case "round":
      return w.tags.includes("round") || w.aspect === 1 || w.default_size.w === w.default_size.h;
    case "square":
      return w.aspect === 1 || w.default_size.w === w.default_size.h || w.tags.includes("square");
    case "wide":
      return (
        w.tags.includes("wide") ||
        (w.aspect !== 1 && w.default_size.w > w.default_size.h) ||
        (screen ? minW <= screen.width && minH <= screen.height : false)
      );
    case "portrait":
      return w.tags.includes("portrait") || (w.aspect !== 1 && w.default_size.h > w.default_size.w);
  }
}

export function designMatchesFilter(
  targets: DesignTarget[],
  shape: ShapeFilter,
  screen: ScreenSizeOption | null,
): boolean {
  if (screen && !templateFits(targets, screen.width, screen.height, screen.round)) {
    return false;
  }
  if (shape === "all") return true;
  if (targets.length === 0) return true;
  return targets.some((tgt) => {
    if ("aspect" in tgt) return tgt.aspect === shape;
    if (shape === "wide") return tgt.width > tgt.height * 2;
    if (shape === "square") return tgt.width === tgt.height;
    if (shape === "portrait") return tgt.height > tgt.width;
    if (shape === "round") return tgt.width === tgt.height;
    return false;
  });
}

export function StorePackageToolbar({
  query,
  onQueryChange,
  searchPlaceholder,
  shape,
  onShapeChange,
  sizeKey,
  onSizeChange,
  sizes,
  onImportZip,
}: {
  query: string;
  onQueryChange: (q: string) => void;
  searchPlaceholder: string;
  shape: ShapeFilter;
  onShapeChange: (s: ShapeFilter) => void;
  sizeKey: string;
  onSizeChange: (key: string) => void;
  sizes: ScreenSizeOption[];
  onImportZip: () => void;
}) {
  const { t } = useTranslation();
  const shapeLabel = t(`plugins.store.shapes.${shape}`);
  const sizeLabel =
    sizeKey === "all" ? t("plugins.store.allSizes") : (sizes.find((s) => s.key === sizeKey)?.label ?? sizeKey);

  return (
    <div className="flex flex-wrap items-center gap-2">
      <div className="relative min-w-[200px] flex-1">
        <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
        <Input
          value={query}
          onChange={(e) => onQueryChange(e.target.value)}
          placeholder={searchPlaceholder}
          aria-label={searchPlaceholder}
          className="pl-8"
        />
      </div>

      <Select value={shape} onValueChange={(v) => v && onShapeChange(v)}>
        <SelectTrigger size="sm" aria-label={t("plugins.store.filterShape")} className="w-36">
          <SelectValue>{shapeLabel}</SelectValue>
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="all">{t("plugins.store.shapes.all")}</SelectItem>
          <SelectItem value="wide">{t("plugins.store.shapes.wide")}</SelectItem>
          <SelectItem value="square">{t("plugins.store.shapes.square")}</SelectItem>
          <SelectItem value="round">{t("plugins.store.shapes.round")}</SelectItem>
          <SelectItem value="portrait">{t("plugins.store.shapes.portrait")}</SelectItem>
        </SelectContent>
      </Select>

      <Select value={sizeKey} onValueChange={(v) => v && onSizeChange(v)}>
        <SelectTrigger size="sm" aria-label={t("plugins.store.filterSize")} className="w-48">
          <SelectValue>{sizeLabel}</SelectValue>
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="all">{t("plugins.store.allSizes")}</SelectItem>
          {sizes.map((s) => (
            <SelectItem key={s.key} value={s.key}>
              {s.label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>

      <Button size="sm" variant="outline" onClick={onImportZip}>
        <Upload /> {t("displays.html.importZip")}
      </Button>
    </div>
  );
}
