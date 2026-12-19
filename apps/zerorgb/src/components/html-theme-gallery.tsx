import { useCallback, useEffect, useMemo, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { Code2, Copy, Download, Plus, Trash2, Upload } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { HtmlParamsForm } from "@/components/html-params-form";
import { HtmlThemeEditor } from "@/components/html-theme-editor";
import {
  createHtmlTheme,
  deleteHtmlTheme,
  exportHtmlTheme,
  importHtmlTheme,
  listHtmlThemes,
  themeFitsScreen,
  type HtmlThemeSummary,
} from "@/lib/html-themes";
import { errorMessage } from "@/lib/api";
import { notify } from "@/lib/notify";
import type { ParamValue } from "@/types/api";
import { cn } from "cn";

interface HtmlThemeGalleryProps {
  selectedThemeId: string;
  params: Record<string, ParamValue>;
  screenWidth: number;
  screenHeight: number;
  screenRound: boolean;
  deviceMaxFps?: number;
  disabled?: boolean;
  onSelectTheme: (themeId: string, params: Record<string, ParamValue>) => void;
  onChangeParams: (params: Record<string, ParamValue>) => void;
}

export function HtmlThemeGallery({
  selectedThemeId,
  params,
  screenWidth,
  screenHeight,
  screenRound,
  deviceMaxFps = 30,
  disabled,
  onSelectTheme,
  onChangeParams,
}: HtmlThemeGalleryProps) {
  const { t } = useTranslation();
  const [themes, setThemes] = useState<HtmlThemeSummary[]>([]);
  const [loading, setLoading] = useState(true);
  const [showAll, setShowAll] = useState(false);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [newExample, setNewExample] = useState<"wide-dashboard" | "square-stats" | "round-ring">("square-stats");
  const [showNewMenu, setShowNewMenu] = useState(false);

  const reload = useCallback(() => {
    listHtmlThemes()
      .then((list) => {
        setThemes(list);
        if (!selectedThemeId && list.length > 0) {
          const fit =
            list.find((item) => themeFitsScreen(item.manifest, screenWidth, screenHeight, screenRound)) ?? list[0];
          const defaults: Record<string, ParamValue> = {};
          for (const p of fit.manifest.params ?? []) {
            defaults[p.key] = p.default;
          }
          onSelectTheme(fit.manifest.id, defaults);
        }
      })
      .catch((e) => notify.error(errorMessage(e)))
      .finally(() => setLoading(false));
  }, [selectedThemeId, screenWidth, screenHeight, screenRound, onSelectTheme]);

  useEffect(() => {
    let dead = false;
    listHtmlThemes()
      .then((list) => {
        if (dead) return;
        setThemes(list);
        if (!selectedThemeId && list.length > 0) {
          const fit =
            list.find((item) => themeFitsScreen(item.manifest, screenWidth, screenHeight, screenRound)) ?? list[0];
          const defaults: Record<string, ParamValue> = {};
          for (const p of fit.manifest.params ?? []) {
            defaults[p.key] = p.default;
          }
          onSelectTheme(fit.manifest.id, defaults);
        }
      })
      .catch((e) => {
        if (!dead) notify.error(errorMessage(e));
      })
      .finally(() => {
        if (!dead) setLoading(false);
      });
    return () => {
      dead = true;
    };
  }, [selectedThemeId, screenWidth, screenHeight, screenRound, onSelectTheme]);

  const visibleThemes = useMemo(() => {
    if (showAll) return themes;
    const fitting = themes.filter((item) => themeFitsScreen(item.manifest, screenWidth, screenHeight, screenRound));
    return fitting.length > 0 ? fitting : themes;
  }, [themes, showAll, screenWidth, screenHeight, screenRound]);

  const activeTheme = useMemo(
    () => themes.find((x) => x.manifest.id === selectedThemeId) ?? visibleThemes[0],
    [themes, visibleThemes, selectedThemeId],
  );

  const handleCreate = async (exampleId: "wide-dashboard" | "square-stats" | "round-ring") => {
    const id = `custom-${Date.now().toString(36)}`;
    try {
      const created = await createHtmlTheme(id, `${exampleId} (Copy)`, exampleId);
      setShowNewMenu(false);
      await listHtmlThemes().then(setThemes);
      const defaults: Record<string, ParamValue> = {};
      for (const p of created.params ?? []) defaults[p.key] = p.default;
      onSelectTheme(created.id, defaults);
      setEditingId(created.id);
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  const handleDuplicate = async () => {
    if (!activeTheme) return;
    const id = `${activeTheme.manifest.id}-${Date.now().toString(36)}`;
    try {
      const created = await createHtmlTheme(id, `${activeTheme.manifest.name} Copy`, activeTheme.manifest.id);
      await listHtmlThemes().then(setThemes);
      const defaults: Record<string, ParamValue> = {};
      for (const p of created.params ?? []) defaults[p.key] = p.default;
      onSelectTheme(created.id, defaults);
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  const handleImport = async () => {
    try {
      const file = await open({
        multiple: false,
        filters: [{ name: "ZIP", extensions: ["zip"] }],
      });
      if (!file || typeof file !== "string") return;
      const manifest = await importHtmlTheme(file);
      await listHtmlThemes().then(setThemes);
      const defaults: Record<string, ParamValue> = {};
      for (const p of manifest.params ?? []) defaults[p.key] = p.default;
      onSelectTheme(manifest.id, defaults);
      notify.success(t("displays.html.imported", { name: manifest.name }));
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  const handleExport = async () => {
    if (!activeTheme) return;
    try {
      const dest = await save({
        defaultPath: `${activeTheme.manifest.id}.zip`,
        filters: [{ name: "ZIP", extensions: ["zip"] }],
      });
      if (!dest) return;
      await exportHtmlTheme(activeTheme.manifest.id, dest);
      notify.success(t("displays.html.exported"));
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  const handleDelete = async () => {
    if (!activeTheme) return;
    try {
      await deleteHtmlTheme(activeTheme.manifest.id);
      const nextList = await listHtmlThemes();
      setThemes(nextList);
      if (nextList.length > 0) {
        const first = nextList[0];
        const defaults: Record<string, ParamValue> = {};
        for (const p of first.manifest.params ?? []) defaults[p.key] = p.default;
        onSelectTheme(first.manifest.id, defaults);
      }
      notify.success(t("displays.html.deleted"));
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  return (
    <div className="flex flex-col gap-4">
      {/* Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-1.5">
          <div className="relative">
            <Button size="sm" variant="outline" disabled={disabled} onClick={() => setShowNewMenu((v) => !v)}>
              <Plus className="mr-1.5 size-3.5" />
              {t("displays.html.new")}
            </Button>
            {showNewMenu && (
              <div className="absolute left-0 top-full z-20 mt-1 flex w-48 flex-col rounded-lg border border-border bg-popover p-1 shadow-lg">
                {(["wide-dashboard", "square-stats", "round-ring"] as const).map((ex) => (
                  <button
                    key={ex}
                    type="button"
                    onClick={() => {
                      setNewExample(ex);
                      void handleCreate(ex);
                    }}
                    className={cn(
                      "rounded-md px-2.5 py-1.5 text-left text-xs hover:bg-muted",
                      newExample === ex && "font-medium",
                    )}
                  >
                    {ex}
                  </button>
                ))}
              </div>
            )}
          </div>
          <Button
            size="sm"
            variant="outline"
            disabled={disabled || !activeTheme}
            onClick={() => activeTheme && setEditingId(activeTheme.manifest.id)}
          >
            <Code2 className="mr-1.5 size-3.5" />
            {t("displays.html.edit")}
          </Button>
          <Button
            size="sm"
            variant="outline"
            disabled={disabled || !activeTheme}
            onClick={() => void handleDuplicate()}
          >
            <Copy className="mr-1.5 size-3.5" />
            {t("displays.html.duplicate")}
          </Button>
          <Button size="sm" variant="outline" disabled={disabled} onClick={() => void handleImport()}>
            <Upload className="mr-1.5 size-3.5" />
            {t("displays.html.importZip")}
          </Button>
          <Button size="sm" variant="outline" disabled={disabled || !activeTheme} onClick={() => void handleExport()}>
            <Download className="mr-1.5 size-3.5" />
            {t("displays.html.exportZip")}
          </Button>
          <Button size="sm" variant="outline" disabled={disabled || !activeTheme} onClick={() => void handleDelete()}>
            <Trash2 className="mr-1.5 size-3.5" />
            {t("common.delete")}
          </Button>
        </div>

        <label className="flex items-center gap-2 text-xs text-muted-foreground">
          <Switch checked={showAll} onCheckedChange={setShowAll} />
          <span>{t("displays.html.showAll")}</span>
        </label>
      </div>

      {/* Gallery */}
      {loading && themes.length === 0 ? (
        <p className="text-xs text-muted-foreground">{t("common.loading")}</p>
      ) : (
        <div className="grid grid-cols-2 gap-2.5 sm:grid-cols-3">
          {visibleThemes.map((item) => {
            const selected = item.manifest.id === activeTheme?.manifest.id;
            return (
              <button
                key={item.manifest.id}
                type="button"
                disabled={disabled}
                onClick={() => {
                  const defaults: Record<string, ParamValue> = {};
                  for (const p of item.manifest.params ?? []) defaults[p.key] = p.default;
                  onSelectTheme(item.manifest.id, defaults);
                }}
                className={cn(
                  "flex flex-col overflow-hidden rounded-lg border text-left transition-colors",
                  selected
                    ? "border-ring bg-popover ring-1 ring-ring"
                    : "border-border bg-card hover:border-border-subtle",
                )}
              >
                <div className="flex aspect-video w-full items-center justify-center bg-black/80 p-1.5">
                  {item.thumbnail_data_url ? (
                    <img
                      src={item.thumbnail_data_url}
                      alt={item.manifest.name}
                      className="max-h-full max-w-full object-contain"
                    />
                  ) : (
                    <Code2 className="size-6 text-muted-foreground" />
                  )}
                </div>
                <div className="flex flex-col px-2.5 py-2">
                  <span className="truncate text-xs font-medium text-foreground">{item.manifest.name}</span>
                  <span className="truncate font-mono text-[10px] text-muted-foreground">{item.manifest.id}</span>
                </div>
              </button>
            );
          })}
        </div>
      )}

      {/* Params Form */}
      {activeTheme && (
        <div className="rounded-lg border border-border bg-card/50 p-3">
          <HtmlParamsForm
            manifest={activeTheme.manifest}
            values={params}
            hasAnimations={activeTheme.has_animations}
            maxFps={deviceMaxFps}
            disabled={disabled}
            onChange={onChangeParams}
          />
        </div>
      )}

      {editingId && <HtmlThemeEditor themeId={editingId} onClose={() => setEditingId(null)} onSaved={() => reload()} />}
    </div>
  );
}
