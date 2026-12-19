import { Download, LayoutGrid, Loader2, RefreshCw, Trash2, TriangleAlert } from "lucide-react";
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
import { cn } from "cn";
import type { DesignTarget, DesignWidgetDep, PluginSource, StoreCompat } from "@/types/api";
import { designMatchesFilter, StorePackageToolbar, useScreenSizeOptions, type ShapeFilter } from "./screen-filter";
import { compatText, localized } from "./store-utils";
import type { PluginStore } from "./use-plugin-store";

interface MergedDesignItem {
  id: string;
  name: string;
  version: string;
  author: string;
  license: string;
  description: string;
  targets: DesignTarget[];
  widgets: DesignWidgetDep[];
  source: PluginSource | null;
  installed_version: string | null;
  update_available: boolean;
  compat: StoreCompat;
  preview_url?: string | null;
  thumbnail_data_url?: string | null;
  in_store: boolean;
}

function formatTarget(tgt: DesignTarget): string {
  return "aspect" in tgt ? tgt.aspect : `${tgt.width}×${tgt.height}`;
}

export function DesignsTab({ store }: { store: PluginStore }) {
  const { t, i18n } = useTranslation();
  const [query, setQuery] = useState("");
  const [shape, setShape] = useState<ShapeFilter>("all");
  const [sizeKey, setSizeKey] = useState<string>("all");
  const [confirm, setConfirm] = useState<{ id: string; name: string } | null>(null);
  const [brokenPreviewIds, setBrokenPreviewIds] = useState<Record<string, boolean>>({});
  const sizeOptions = useScreenSizeOptions();
  const selectedScreen = sizeOptions.find((s) => s.key === sizeKey) ?? null;

  const items = useMemo<MergedDesignItem[]>(() => {
    const localById = new Map(store.localDesigns.map((d) => [d.id, d]));
    const out: MergedDesignItem[] = [];
    const seen = new Set<string>();

    for (const d of store.view?.designs ?? []) {
      seen.add(d.id);
      const local = localById.get(d.id);
      out.push({
        id: d.id,
        name: localized(d.names, i18n.language, d.name),
        version: d.version,
        author: d.author,
        license: d.license,
        description: localized(d.description, i18n.language, ""),
        targets: d.targets,
        widgets: d.widgets,
        source: d.source ?? local?.source ?? null,
        installed_version: d.installed_version ?? local?.version ?? null,
        update_available: d.update_available,
        compat: d.compat,
        preview_url: d.preview_url,
        thumbnail_data_url: local?.thumbnail_data_url,
        in_store: true,
      });
    }

    for (const local of store.localDesigns) {
      if (seen.has(local.id)) continue;
      out.push({
        id: local.id,
        name: local.name,
        version: local.version,
        author: local.author,
        license: local.license,
        description: "",
        targets: local.targets,
        widgets: local.widgets,
        source: local.source,
        installed_version: local.version,
        update_available: false,
        compat: { state: "ok" },
        thumbnail_data_url: local.thumbnail_data_url,
        in_store: false,
      });
    }

    return out;
  }, [store.view?.designs, store.localDesigns, i18n.language]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return items.filter((d) => {
      if (!designMatchesFilter(d.targets, shape, selectedScreen)) return false;
      if (!q) return true;
      return [d.id, d.name, d.author, d.description, ...d.widgets.map((w) => w.id)]
        .join("\n")
        .toLowerCase()
        .includes(q);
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
        searchPlaceholder={t("plugins.store.searchDesigns")}
        shape={shape}
        onShapeChange={setShape}
        sizeKey={sizeKey}
        onSizeChange={setSizeKey}
        sizes={sizeOptions}
        onImportZip={() => void store.importZip()}
      />

      {filtered.length === 0 ? (
        <EmptyState title={t("plugins.store.noDesigns")} />
      ) : (
        <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
          {filtered.map((d) => {
            const key = `design:${d.id}`;
            const busy = store.packageBusy[key];
            const error = store.packageFailed[key];
            const incompatible = compatText(t, d.compat);
            const isLocal = d.source === "local";
            const canUninstall = d.source === "store";
            const isRound = d.targets.some((tgt) => "aspect" in tgt && tgt.aspect === "round");
            const previewSrc =
              d.preview_url && !brokenPreviewIds[d.id] ? d.preview_url : (d.thumbnail_data_url ?? null);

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
            } else if (d.update_available && !incompatible && d.in_store) {
              action = (
                <Button size="sm" onClick={() => void store.installDesign(d.id, d.name, true)}>
                  <RefreshCw /> {t("plugins.store.update")}
                </Button>
              );
            } else if (d.installed_version !== null) {
              action = <Badge variant="secondary">{t("plugins.store.installedBadge")}</Badge>;
            } else if (d.in_store) {
              action = (
                <Button
                  size="sm"
                  disabled={!!incompatible}
                  onClick={() => void store.installDesign(d.id, d.name, false)}
                >
                  <Download /> {t(error ? "plugins.store.retry" : "plugins.store.install")}
                </Button>
              );
            }

            return (
              <div
                key={d.id}
                className="flex flex-col gap-3 rounded-xl bg-card p-4 text-card-foreground ring-1 ring-foreground/10"
              >
                <div className="flex h-32 w-full items-center justify-center overflow-hidden rounded-lg bg-[#0b0d12] p-2">
                  {previewSrc ? (
                    <img
                      src={previewSrc}
                      alt={d.name}
                      onError={() => setBrokenPreviewIds((prev) => ({ ...prev, [d.id]: true }))}
                      className={cn("max-h-full max-w-full object-contain", isRound && "rounded-full")}
                    />
                  ) : (
                    <LayoutGrid className="size-6 text-muted-foreground" />
                  )}
                </div>

                <div className="flex items-start justify-between gap-3">
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="text-sm font-medium break-words">{d.name}</span>
                      {d.source && d.source !== "local" && (
                        <Badge variant="outline">{t(`plugins.source.${d.source}`)}</Badge>
                      )}
                    </div>
                    <p className="text-xs text-muted-foreground">
                      v{d.version}
                      {d.author ? ` · ${d.author}` : ""}
                      {d.license ? ` · ${d.license}` : ""}
                    </p>
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    {action}
                    {canUninstall && (
                      <Button
                        size="icon-sm"
                        variant="outline"
                        disabled={!!busy}
                        title={t("plugins.store.uninstall")}
                        aria-label={t("plugins.store.uninstall")}
                        onClick={() => setConfirm({ id: d.id, name: d.name })}
                      >
                        <Trash2 className="size-3.5" />
                      </Button>
                    )}
                  </div>
                </div>

                {d.description && <p className="text-xs text-muted-foreground">{d.description}</p>}

                <div className="flex flex-wrap items-center gap-1.5">
                  {d.targets.map((tgt, i) => (
                    <Badge key={i} variant="secondary">
                      {formatTarget(tgt)}
                    </Badge>
                  ))}
                  {d.widgets.length > 0 && (
                    <span className="text-xs text-muted-foreground">
                      {t("plugins.store.usesWidgets", { widgets: d.widgets.map((w) => w.id).join(", ") })}
                    </span>
                  )}
                </div>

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
            <AlertDialogDescription>{t("plugins.store.uninstallDesignBody")}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
            <AlertDialogAction
              onClick={() => {
                if (confirm) void store.uninstallDesign(confirm.id, confirm.name);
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
