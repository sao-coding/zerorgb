import { useState } from "react";
import { Copy, Pencil, Plus, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { CANVAS_PRESETS, instantiatePreset, presetCategoryFor, type CanvasPreset } from "@/lib/canvas-presets";
import type { CanvasLayer, Rgb, SavedCanvasSummary } from "@/types/api";
import { cn } from "cn";

interface CanvasGalleryProps {
  width: number;
  height: number;
  round: boolean;
  designs: SavedCanvasSummary[];
  onLoadDesign: (name: string, bg: Rgb, layers: CanvasLayer[]) => void;
  onApplyPreset: (name: string, bg: Rgb, layers: CanvasLayer[]) => void;
  onRename: (id: string, name: string) => void;
  onDuplicate: (id: string) => void;
  onDelete: (id: string) => void;
}

function scaleLayers(layers: CanvasLayer[], fromW: number, fromH: number, toW: number, toH: number): CanvasLayer[] {
  if (fromW === toW && fromH === toH) return structuredClone(layers);
  const sx = toW / Math.max(1, fromW);
  const sy = toH / Math.max(1, fromH);
  return layers.map((l) => ({
    ...structuredClone(l),
    x: Math.round(l.x * sx),
    y: Math.round(l.y * sy),
    w: Math.max(12, Math.round(l.w * sx)),
    h: Math.max(12, Math.round(l.h * sy)),
  }));
}

export function CanvasGallery({
  width,
  height,
  round,
  designs,
  onLoadDesign,
  onApplyPreset,
  onRename,
  onDuplicate,
  onDelete,
}: CanvasGalleryProps) {
  const { t } = useTranslation();
  const [showAll, setShowAll] = useState(false);
  const [showPresets, setShowPresets] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editName, setEditName] = useState("");

  const category = presetCategoryFor(width, height, round ? "circle" : "rect");
  const matchingPresets = CANVAS_PRESETS.filter((p) => p.category === category);
  const visibleDesigns = showAll
    ? designs
    : designs.filter((d) => d.width === width && d.height === height && d.round === round);

  const pickPreset = (p: CanvasPreset) => {
    const inst = instantiatePreset(p, width, height);
    onApplyPreset(t(p.nameKey), inst.background_color, inst.layers);
    setShowPresets(false);
  };

  return (
    <div className="flex flex-col gap-2.5 rounded-lg border border-border bg-card/40 p-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <span className="text-xs font-medium text-foreground">{t("displays.canvas.designs")}</span>
          <button
            type="button"
            onClick={() => setShowAll((v) => !v)}
            className="rounded border border-border px-2 py-0.5 text-[11px] text-muted-foreground hover:text-foreground"
          >
            {showAll ? t("displays.canvas.filterMatching") : t("displays.canvas.showAllDesigns")}
          </button>
        </div>
        <Button
          type="button"
          variant="outline"
          size="sm"
          className="h-7 text-xs"
          onClick={() => setShowPresets((v) => !v)}
        >
          <Plus className="mr-1 size-3.5" />
          {t("displays.canvas.newFromPreset")}
        </Button>
      </div>

      {showPresets && (
        <div className="grid grid-cols-2 gap-2 rounded-md border border-border bg-background/60 p-2 sm:grid-cols-4">
          {matchingPresets.map((p) => (
            <button
              key={p.id}
              type="button"
              onClick={() => pickPreset(p)}
              className="flex flex-col items-start gap-1 rounded-md border border-border bg-card px-2.5 py-2 text-left text-xs transition-colors hover:border-ring"
            >
              <span className="font-medium text-foreground">{t(p.nameKey)}</span>
              <span className="text-[11px] text-muted-foreground">
                {p.layers.length} {t("displays.canvas.layersCount")}
              </span>
            </button>
          ))}
        </div>
      )}

      {visibleDesigns.length === 0 ? (
        <p className="py-2 text-xs text-muted-foreground">{t("displays.canvas.noSavedDesigns")}</p>
      ) : (
        <div className="grid grid-cols-2 gap-2 sm:grid-cols-3 md:grid-cols-4">
          {visibleDesigns.map((d) => (
            <div
              key={d.id}
              className="group flex flex-col overflow-hidden rounded-md border border-border bg-card/70 transition-colors hover:border-ring"
            >
              <button
                type="button"
                onClick={() =>
                  onLoadDesign(d.name, d.background_color, scaleLayers(d.layers, d.width, d.height, width, height))
                }
                className="flex h-20 w-full items-center justify-center bg-[#0b0d12] p-1"
              >
                {d.thumbnail_data_url ? (
                  <img
                    src={d.thumbnail_data_url}
                    alt={d.name}
                    className={cn("max-h-full max-w-full object-contain", d.round && "rounded-full")}
                  />
                ) : (
                  <span className="text-[11px] text-muted-foreground">
                    {d.width}×{d.height}
                  </span>
                )}
              </button>
              <div className="flex items-center gap-1 border-t border-border px-2 py-1">
                {editingId === d.id ? (
                  <Input
                    className="h-6 text-[11px]"
                    value={editName}
                    onChange={(e) => setEditName(e.target.value)}
                    onBlur={() => {
                      if (editName.trim()) onRename(d.id, editName.trim());
                      setEditingId(null);
                    }}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") {
                        if (editName.trim()) onRename(d.id, editName.trim());
                        setEditingId(null);
                      } else if (e.key === "Escape") {
                        setEditingId(null);
                      }
                    }}
                  />
                ) : (
                  <span className="min-w-0 flex-1 truncate text-[11px] font-medium text-foreground" title={d.name}>
                    {d.name}
                  </span>
                )}
                <button
                  type="button"
                  className="rounded p-0.5 text-muted-foreground hover:bg-muted hover:text-foreground"
                  title={t("displays.canvas.rename")}
                  onClick={() => {
                    setEditingId(d.id);
                    setEditName(d.name);
                  }}
                >
                  <Pencil className="size-3" />
                </button>
                <button
                  type="button"
                  className="rounded p-0.5 text-muted-foreground hover:bg-muted hover:text-foreground"
                  title={t("displays.canvas.duplicate")}
                  onClick={() => onDuplicate(d.id)}
                >
                  <Copy className="size-3" />
                </button>
                <button
                  type="button"
                  className="rounded p-0.5 text-destructive/80 hover:bg-destructive/15 hover:text-destructive"
                  title={t("displays.canvas.delete")}
                  onClick={() => onDelete(d.id)}
                >
                  <Trash2 className="size-3" />
                </button>
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
