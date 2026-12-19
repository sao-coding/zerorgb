import { useEffect, useState } from "react";
import { Check, Copy, Download, LayoutGrid, Pencil, Trash2, Upload } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
} from "@/components/ui/context-menu";
import { Dialog, DialogContent, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { previewDesignThumbnail } from "@/lib/api";
import { instantiateTemplate, templateFits, type DesignTarget, type DesignTemplate } from "@/lib/design-templates";
import type { CanvasLayer, Rgb, SavedCanvasSummary } from "@/types/api";
import { cn } from "cn";

interface DesignsDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  width: number;
  height: number;
  round: boolean;
  templates: DesignTemplate[];
  savedDesigns: SavedCanvasSummary[];
  onApplyTemplate: (tpl: DesignTemplate) => void;
  onApplySaved: (name: string, bg: Rgb, layers: CanvasLayer[], background: string | null) => void;
  onDuplicateTemplate: (tpl: DesignTemplate) => void;
  onExportTemplate: (tpl: DesignTemplate) => void;
  onExportSaved: (id: string) => void;
  onImport: () => void;
  onRenameSaved: (id: string, name: string) => void;
  onDuplicateSaved: (id: string) => void;
  onDeleteSaved: (id: string) => void;
}

const templateThumbCache = new Map<string, string>();

function targetSizeForTemplate(
  targets: DesignTarget[],
  curW: number,
  curH: number,
  curRound: boolean,
): { w: number; h: number; round: boolean } {
  if (templateFits(targets, curW, curH, curRound)) {
    return { w: curW, h: curH, round: curRound };
  }
  const first = targets[0];
  if (!first) return { w: curW, h: curH, round: curRound };
  if ("width" in first) return { w: first.width, h: first.height, round: false };
  if (first.aspect === "round") return { w: 400, h: 400, round: true };
  if (first.aspect === "wide") return { w: 1920, h: 480, round: false };
  if (first.aspect === "portrait") return { w: 320, h: 480, round: false };
  return { w: 320, h: 320, round: false };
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

function TemplateThumbnail({
  tpl,
  curW,
  curH,
  curRound,
}: {
  tpl: DesignTemplate;
  curW: number;
  curH: number;
  curRound: boolean;
}) {
  const sz = targetSizeForTemplate(tpl.targets, curW, curH, curRound);
  const dpr = typeof window !== "undefined" ? Math.min(3, Math.max(1, window.devicePixelRatio || 1)) : 1;
  const maxEdge = Math.round(240 * dpr);
  const cacheKey = `${tpl.id}:${sz.w}x${sz.h}:${sz.round ? 1 : 0}:${maxEdge}`;
  const [thumb, setThumb] = useState<{ key: string; url: string } | undefined>(() => {
    const c = templateThumbCache.get(cacheKey);
    return c ? { key: cacheKey, url: c } : undefined;
  });

  useEffect(() => {
    if (templateThumbCache.has(cacheKey)) return;
    let dead = false;
    const inst = instantiateTemplate(tpl, sz.w, sz.h);
    previewDesignThumbnail({
      width: sz.w,
      height: sz.h,
      round: sz.round,
      backgroundColor: inst.background_color,
      layers: inst.layers,
      maxEdge,
    })
      .then((url) => {
        templateThumbCache.set(cacheKey, url);
        if (!dead) setThumb({ key: cacheKey, url });
      })
      .catch(() => {});
    return () => {
      dead = true;
    };
  }, [cacheKey, tpl, sz.w, sz.h, sz.round, maxEdge]);

  const resolvedThumb = thumb?.key === cacheKey ? thumb.url : templateThumbCache.get(cacheKey);
  if (resolvedThumb) {
    return (
      <img
        src={resolvedThumb}
        alt=""
        className={cn("max-h-full max-w-full object-contain", sz.round && "rounded-full")}
      />
    );
  }
  return (
    <span className="text-[11px] text-muted-foreground">
      {sz.w} × {sz.h}
    </span>
  );
}

interface DesignCardProps {
  title: string;
  subtitle: string;
  round: boolean;
  thumbnail: React.ReactNode;
  isUser: boolean;
  editing?: boolean;
  editName?: string;
  onEditNameChange?: (v: string) => void;
  onCommitRename?: () => void;
  onCancelRename?: () => void;
  onApply: () => void;
  onStartRename?: () => void;
  onDuplicate: () => void;
  onExport: () => void;
  onDelete?: () => void;
}

function DesignCard({
  title,
  subtitle,
  thumbnail,
  isUser,
  editing,
  editName,
  onEditNameChange,
  onCommitRename,
  onCancelRename,
  onApply,
  onStartRename,
  onDuplicate,
  onExport,
  onDelete,
}: DesignCardProps) {
  const { t } = useTranslation();

  return (
    <ContextMenu>
      <ContextMenuTrigger
        render={
          <div className="group flex flex-col overflow-hidden rounded-lg border border-border bg-card/70 transition-colors hover:border-ring" />
        }
      >
        <button
          type="button"
          onClick={onApply}
          className="flex h-28 w-full items-center justify-center bg-[#0b0d12] p-2 outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          {thumbnail}
        </button>

        <div className="flex flex-col gap-1 border-t border-border px-2.5 py-2">
          <div className="flex items-center gap-1">
            {editing ? (
              <Input
                className="h-6 text-xs"
                value={editName ?? ""}
                onChange={(e) => onEditNameChange?.(e.target.value)}
                onBlur={() => onCommitRename?.()}
                onKeyDown={(e) => {
                  if (e.key === "Enter") onCommitRename?.();
                  else if (e.key === "Escape") onCancelRename?.();
                }}
              />
            ) : (
              <button
                type="button"
                onClick={onApply}
                className="min-w-0 flex-1 truncate text-left text-xs font-medium text-foreground hover:underline"
                title={title}
              >
                {title}
              </button>
            )}
          </div>
          <div className="flex items-center justify-between gap-1">
            <span className="truncate text-[11px] text-muted-foreground">{subtitle}</span>
            <div className="flex items-center gap-0.5">
              {isUser && onStartRename && (
                <button
                  type="button"
                  className="rounded p-1 text-muted-foreground hover:bg-muted hover:text-foreground"
                  title={t("displays.canvas.rename")}
                  onClick={onStartRename}
                >
                  <Pencil className="size-3" />
                </button>
              )}
              <button
                type="button"
                className="rounded p-1 text-muted-foreground hover:bg-muted hover:text-foreground"
                title={t("displays.canvas.duplicate")}
                onClick={onDuplicate}
              >
                <Copy className="size-3" />
              </button>
              <button
                type="button"
                className="rounded p-1 text-muted-foreground hover:bg-muted hover:text-foreground"
                title={t("displays.canvas.exportDesign")}
                onClick={onExport}
              >
                <Download className="size-3" />
              </button>
              {isUser && onDelete && (
                <button
                  type="button"
                  className="rounded p-1 text-destructive/80 hover:bg-destructive/15 hover:text-destructive"
                  title={t("displays.canvas.delete")}
                  onClick={onDelete}
                >
                  <Trash2 className="size-3" />
                </button>
              )}
            </div>
          </div>
        </div>
      </ContextMenuTrigger>
      <ContextMenuContent>
        <ContextMenuItem onClick={onApply}>
          <Check />
          {t("displays.canvas.applyDesign")}
        </ContextMenuItem>
        {isUser && onStartRename && (
          <ContextMenuItem onClick={onStartRename}>
            <Pencil />
            {t("displays.canvas.rename")}
          </ContextMenuItem>
        )}
        <ContextMenuItem onClick={onDuplicate}>
          <Copy />
          {t("displays.canvas.duplicate")}
        </ContextMenuItem>
        <ContextMenuItem onClick={onExport}>
          <Download />
          {t("displays.canvas.exportDesignShort")}
        </ContextMenuItem>
        {isUser && onDelete && (
          <>
            <ContextMenuSeparator />
            <ContextMenuItem variant="destructive" onClick={onDelete}>
              <Trash2 />
              {t("displays.canvas.delete")}
            </ContextMenuItem>
          </>
        )}
      </ContextMenuContent>
    </ContextMenu>
  );
}

export function DesignsDialog({
  open,
  onOpenChange,
  width,
  height,
  round,
  templates,
  savedDesigns,
  onApplyTemplate,
  onApplySaved,
  onDuplicateTemplate,
  onExportTemplate,
  onExportSaved,
  onImport,
  onRenameSaved,
  onDuplicateSaved,
  onDeleteSaved,
}: DesignsDialogProps) {
  const { t } = useTranslation();
  const [tab, setTab] = useState<"templates" | "saved">("templates");
  const [showAll, setShowAll] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editName, setEditName] = useState("");

  const templateName = (tpl: DesignTemplate) =>
    tpl.nameKey ? t(tpl.nameKey, { defaultValue: tpl.name ?? tpl.id }) : (tpl.name ?? tpl.id);

  const visibleTemplates = showAll
    ? templates
    : templates.filter((tpl) => templateFits(tpl.targets, width, height, round));
  const visibleSaved = showAll
    ? savedDesigns
    : savedDesigns.filter((d) => d.width === width && d.height === height && d.round === round);

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="flex max-h-[85vh] w-[94vw] flex-col gap-3 p-4 sm:max-w-4xl">
        <DialogHeader className="flex flex-row flex-wrap items-center justify-between gap-2 pr-8">
          <div className="flex items-center gap-2">
            <LayoutGrid className="size-4 text-muted-foreground" />
            <DialogTitle>{t("displays.canvas.designsPickerTitle")}</DialogTitle>
            <span className="font-mono text-xs text-muted-foreground">
              {width} × {height}
            </span>
          </div>
          <div className="flex items-center gap-2">
            <Button
              type="button"
              variant="outline"
              size="sm"
              className="h-7 text-xs"
              onClick={() => setShowAll((v) => !v)}
            >
              {showAll ? t("displays.canvas.filterMatching") : t("displays.canvas.showAllDesigns")}
            </Button>
            <Button type="button" variant="outline" size="sm" className="h-7 text-xs" onClick={onImport}>
              <Upload className="mr-1 size-3.5" />
              {t("displays.canvas.importDesign")}
            </Button>
          </div>
        </DialogHeader>

        <Tabs value={tab} onValueChange={(v) => setTab(v as "templates" | "saved")} className="min-h-0 flex-1">
          <TabsList>
            <TabsTrigger value="templates">
              {t("displays.canvas.templates")}
              <Badge variant="secondary" className="ml-1 h-4 px-1.5 text-[10px]">
                {visibleTemplates.length}
              </Badge>
            </TabsTrigger>
            <TabsTrigger value="saved">
              {t("displays.canvas.myDesigns")}
              <Badge variant="secondary" className="ml-1 h-4 px-1.5 text-[10px]">
                {visibleSaved.length}
              </Badge>
            </TabsTrigger>
          </TabsList>

          <TabsContent value="templates" className="mt-2 min-h-0 overflow-y-auto pr-1">
            {visibleTemplates.length === 0 ? (
              <p className="py-8 text-center text-xs text-muted-foreground">{t("displays.canvas.noTemplates")}</p>
            ) : (
              <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 md:grid-cols-4">
                {visibleTemplates.map((tpl) => {
                  const sz = targetSizeForTemplate(tpl.targets, width, height, round);
                  return (
                    <DesignCard
                      key={tpl.id}
                      title={templateName(tpl)}
                      subtitle={`${tpl.layers.length} ${t("displays.canvas.layersCount")}`}
                      round={sz.round}
                      isUser={false}
                      thumbnail={<TemplateThumbnail tpl={tpl} curW={width} curH={height} curRound={round} />}
                      onApply={() => {
                        onApplyTemplate(tpl);
                        onOpenChange(false);
                      }}
                      onDuplicate={() => onDuplicateTemplate(tpl)}
                      onExport={() => onExportTemplate(tpl)}
                    />
                  );
                })}
              </div>
            )}
          </TabsContent>

          <TabsContent value="saved" className="mt-2 min-h-0 overflow-y-auto pr-1">
            {visibleSaved.length === 0 ? (
              <p className="py-8 text-center text-xs text-muted-foreground">{t("displays.canvas.noSavedDesigns")}</p>
            ) : (
              <div className="grid grid-cols-2 gap-3 sm:grid-cols-3 md:grid-cols-4">
                {visibleSaved.map((d) => (
                  <DesignCard
                    key={d.id}
                    title={d.name}
                    subtitle={`${d.width}×${d.height} · ${d.layers.length} ${t("displays.canvas.layersCount")}`}
                    round={d.round}
                    isUser
                    editing={editingId === d.id}
                    editName={editName}
                    onEditNameChange={setEditName}
                    onCommitRename={() => {
                      if (editName.trim()) onRenameSaved(d.id, editName.trim());
                      setEditingId(null);
                    }}
                    onCancelRename={() => setEditingId(null)}
                    thumbnail={
                      d.thumbnail_data_url ? (
                        <img
                          src={d.thumbnail_data_url}
                          alt={d.name}
                          className={cn("max-h-full max-w-full object-contain", d.round && "rounded-full")}
                        />
                      ) : (
                        <span className="text-[11px] text-muted-foreground">
                          {d.width} × {d.height}
                        </span>
                      )
                    }
                    onApply={() => {
                      onApplySaved(
                        d.name,
                        d.background_color,
                        scaleLayers(d.layers, d.width, d.height, width, height),
                        d.background ?? null,
                      );
                      onOpenChange(false);
                    }}
                    onStartRename={() => {
                      setEditingId(d.id);
                      setEditName(d.name);
                    }}
                    onDuplicate={() => onDuplicateSaved(d.id)}
                    onExport={() => onExportSaved(d.id)}
                    onDelete={() => onDeleteSaved(d.id)}
                  />
                ))}
              </div>
            )}
          </TabsContent>
        </Tabs>
      </DialogContent>
    </Dialog>
  );
}
