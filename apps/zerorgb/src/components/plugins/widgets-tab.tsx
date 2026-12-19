import { Code2, Download, Loader2, RefreshCw, Trash2, TriangleAlert } from "lucide-react";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { EmptyState } from "@/components/section-card";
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
import type { PluginSource, StoreCompat, StoreWidgetSize } from "@/types/api";
import { StorePackageToolbar, useScreenSizeOptions, widgetMatchesFilter, type ShapeFilter } from "./screen-filter";
import { compatText, localized } from "./store-utils";
import type { PluginStore } from "./use-plugin-store";

interface MergedWidgetItem {
  id: string;
  name: string;
  version: string;
  author: string;
  license: string;
  description: string;
  tags: string[];
  default_size: StoreWidgetSize;
  min_size?: StoreWidgetSize | null;
  aspect?: number | null;
  source: PluginSource | null;
  installed_version: string | null;
  update_available: boolean;
  compat: StoreCompat;
  preview_url?: string | null;
  thumbnail_data_url?: string | null;
  in_store: boolean;
}

export function WidgetsTab({ store }: { store: PluginStore }) {
  const { t, i18n } = useTranslation();
  const [query, setQuery] = useState("");
  const [shape, setShape] = useState<ShapeFilter>("all");
  const [sizeKey, setSizeKey] = useState<string>("all");
  const [confirm, setConfirm] = useState<{ id: string; name: string } | null>(null);
  const [brokenPreviewIds, setBrokenPreviewIds] = useState<Record<string, boolean>>({});
  const sizeOptions = useScreenSizeOptions();
  const selectedScreen = sizeOptions.find((s) => s.key === sizeKey) ?? null;

  const items = useMemo<MergedWidgetItem[]>(() => {
    const localById = new Map(store.localWidgets.map((w) => [w.manifest.id, w]));
    const out: MergedWidgetItem[] = [];
    const seen = new Set<string>();

    for (const w of store.view?.widgets ?? []) {
      seen.add(w.id);
      const local = localById.get(w.id);
      out.push({
        id: w.id,
        name: localized(w.names, i18n.language, w.name),
        version: w.version,
        author: w.author,
        license: w.license,
        description: localized(w.description, i18n.language, ""),
        tags: w.tags,
        default_size: w.default_size,
        min_size: w.min_size,
        aspect: w.aspect,
        source: w.source ?? local?.source ?? null,
        installed_version: w.installed_version ?? local?.manifest.version ?? null,
        update_available: w.update_available,
        compat: w.compat,
        preview_url: w.preview_url,
        thumbnail_data_url: local?.thumbnail_data_url,
        in_store: true,
      });
    }

    for (const local of store.localWidgets) {
      if (seen.has(local.manifest.id)) continue;
      out.push({
        id: local.manifest.id,
        name: local.manifest.name,
        version: local.manifest.version ?? "1.0.0",
        author: local.manifest.author ?? "",
        license: local.manifest.license ?? "",
        description: "",
        tags: local.manifest.tags ?? [],
        default_size: local.manifest.default_size ?? { w: 200, h: 200 },
        min_size: local.manifest.min_size,
        aspect: local.manifest.aspect,
        source: local.source ?? (local.installed ? "local" : "bundled"),
        installed_version: local.manifest.version ?? "1.0.0",
        update_available: false,
        compat: { state: "ok" },
        thumbnail_data_url: local.thumbnail_data_url,
        in_store: false,
      });
    }

    return out;
  }, [store.view?.widgets, store.localWidgets, i18n.language]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return items.filter((w) => {
      if (!widgetMatchesFilter(w, shape, selectedScreen)) return false;
      if (!q) return true;
      return [w.id, w.name, w.author, w.description, ...w.tags].join("\n").toLowerCase().includes(q);
    });
  }, [items, query, shape, selectedScreen]);

  return (
    <>
      {store.indexError && (
        <div role="alert" className="flex gap-2 rounded-xl border border-border bg-card p-3 text-sm">
          <TriangleAlert className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
          <div className="min-w-0">
            <p className="font-medium">
              {t(
                store.indexError.kind === "not_configured"
                  ? "plugins.store.notConfigured"
                  : "plugins.store.unavailable",
              )}
            </p>
            <p className="text-xs break-words text-muted-foreground">{store.indexError.text}</p>
          </div>
        </div>
      )}

      <StorePackageToolbar
        query={query}
        onQueryChange={setQuery}
        searchPlaceholder={t("plugins.store.searchWidgets")}
        shape={shape}
        onShapeChange={setShape}
        sizeKey={sizeKey}
        onSizeChange={setSizeKey}
        sizes={sizeOptions}
        onImportZip={() => void store.importZip()}
      />

      {filtered.length === 0 ? (
        <EmptyState title={t("plugins.store.noWidgets")} />
      ) : (
        <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
          {filtered.map((w) => {
            const key = `widget:${w.id}`;
            const busy = store.packageBusy[key];
            const error = store.packageFailed[key];
            const incompatible = compatText(t, w.compat);
            const isLocal = w.source === "local";
            const canUninstall = w.source === "store";
            const previewSrc =
              w.preview_url && !brokenPreviewIds[w.id] ? w.preview_url : (w.thumbnail_data_url ?? null);

            let action = null;
            if (busy) {
              action = (
                <Button size="sm" disabled>
                  <Loader2 className="animate-spin" />{" "}
                  {t(
                    busy === "update"
                      ? "plugins.store.updating"
                      : busy === "uninstall"
                        ? "plugins.store.uninstalling"
                        : "plugins.store.installing",
                  )}
                </Button>
              );
            } else if (isLocal) {
              action = <Badge variant="outline">{t("plugins.source.local")}</Badge>;
            } else if (w.update_available && !incompatible && w.in_store) {
              action = (
                <Button size="sm" onClick={() => void store.installWidget(w.id, w.name, true)}>
                  <RefreshCw /> {t("plugins.store.update")}
                </Button>
              );
            } else if (w.installed_version !== null) {
              action = <Badge variant="secondary">{t("plugins.store.installedBadge")}</Badge>;
            } else if (w.in_store) {
              action = (
                <Button
                  size="sm"
                  disabled={!!incompatible}
                  onClick={() => void store.installWidget(w.id, w.name, false)}
                >
                  <Download /> {t(error ? "plugins.store.retry" : "plugins.store.install")}
                </Button>
              );
            }

            return (
              <div
                key={w.id}
                className="flex flex-col gap-3 rounded-xl bg-card p-4 text-card-foreground ring-1 ring-foreground/10"
              >
                <div className="flex h-28 w-full items-center justify-center overflow-hidden rounded-lg bg-[#0b0d12] p-2">
                  {previewSrc ? (
                    <img
                      src={previewSrc}
                      alt={w.name}
                      onError={() => setBrokenPreviewIds((prev) => ({ ...prev, [w.id]: true }))}
                      className="max-h-full max-w-full object-contain"
                    />
                  ) : (
                    <Code2 className="size-6 text-muted-foreground" />
                  )}
                </div>

                <div className="flex items-start justify-between gap-3">
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="text-sm font-medium break-words">{w.name}</span>
                      {w.source && w.source !== "local" && (
                        <Badge variant="outline">{t(`plugins.source.${w.source}`)}</Badge>
                      )}
                    </div>
                    <p className="text-xs text-muted-foreground">
                      v{w.version}
                      {w.author ? ` · ${w.author}` : ""}
                      {w.license ? ` · ${w.license}` : ""}
                      {` · ${w.default_size.w}×${w.default_size.h}`}
                    </p>
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    {action}
                    {w.installed_version !== null && (
                      <Button
                        size="icon-sm"
                        variant="ghost"
                        title={t("plugins.store.exportZip")}
                        aria-label={t("plugins.store.exportZip")}
                        onClick={() => void store.exportWidget(w.id)}
                      >
                        <Download className="size-3.5" />
                      </Button>
                    )}
                    {canUninstall && (
                      <Button
                        size="icon-sm"
                        variant="outline"
                        disabled={!!busy}
                        title={t("plugins.store.uninstall")}
                        aria-label={t("plugins.store.uninstall")}
                        onClick={() => setConfirm({ id: w.id, name: w.name })}
                      >
                        <Trash2 className="size-3.5" />
                      </Button>
                    )}
                  </div>
                </div>

                {w.description && <p className="text-xs text-muted-foreground">{w.description}</p>}

                {w.tags.length > 0 && (
                  <div className="flex flex-wrap gap-1.5">
                    {w.tags.map((tag) => (
                      <Badge key={tag} variant="secondary">
                        {tag}
                      </Badge>
                    ))}
                  </div>
                )}

                {isLocal && <p className="text-xs text-muted-foreground">{t("plugins.store.localHint")}</p>}

                {incompatible && (
                  <p className="flex items-center gap-1.5 text-xs text-muted-foreground">
                    <TriangleAlert className="size-3.5" /> {incompatible}
                  </p>
                )}

                {busy && (
                  <div className="h-1 w-full animate-pulse rounded bg-primary/50" role="progressbar" aria-busy="true" />
                )}
                {error && (
                  <p role="alert" className="text-xs break-words text-destructive">
                    {error}
                  </p>
                )}
              </div>
            );
          })}
        </div>
      )}

      <AlertDialog open={confirm !== null} onOpenChange={(o) => !o && setConfirm(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("plugins.store.uninstallTitle", { name: confirm?.name })}</AlertDialogTitle>
            <AlertDialogDescription>{t("plugins.store.uninstallWidgetBody")}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
            <AlertDialogAction
              onClick={() => {
                if (confirm) void store.uninstallWidget(confirm.id, confirm.name);
                setConfirm(null);
              }}
            >
              {t("plugins.store.uninstall")}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </>
  );
}
