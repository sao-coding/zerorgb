import { Loader2, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { EmptyState } from "@/components/section-card";
import { Button } from "@/components/ui/button";
import type { PluginStore } from "./use-plugin-store";
import { entryName } from "./store-utils";

export function UpdatesTab({ store }: { store: PluginStore }) {
  const { t, i18n } = useTranslation();
  const updates = store.view?.updates ?? [];
  if (updates.length === 0) {
    return (
      <EmptyState
        title={t("plugins.store.noUpdates")}
        hint={store.view ? t("plugins.store.noUpdatesHint") : undefined}
      />
    );
  }

  const isBusy = (u: (typeof updates)[number]) =>
    u.kind === "widget"
      ? store.packageBusy[`widget:${u.id}`]
      : u.kind === "design"
        ? store.packageBusy[`design:${u.id}`]
        : store.busy[u.id];

  const getFailed = (u: (typeof updates)[number]) =>
    u.kind === "widget"
      ? store.packageFailed[`widget:${u.id}`]
      : u.kind === "design"
        ? store.packageFailed[`design:${u.id}`]
        : store.failed[u.id];

  const runUpdate = (u: (typeof updates)[number], name: string) => {
    if (u.kind === "widget") return store.installWidget(u.id, name, true);
    if (u.kind === "design") return store.installDesign(u.id, name, true);
    return store.install(u.id, name, true);
  };

  const idle = updates.filter((u) => !isBusy(u));
  return (
    <>
      <div className="flex justify-end">
        <Button
          size="sm"
          variant="outline"
          disabled={idle.length === 0}
          onClick={() => idle.forEach((u) => void runUpdate(u, u.name))}
        >
          <RefreshCw /> {t("plugins.store.updateAll")}
        </Button>
      </div>
      {updates.map((u) => {
        const entry = store.view?.entries.find((e) => e.id === u.id);
        const name =
          u.kind === "widget" || u.kind === "design" ? u.name : entry ? entryName(entry, i18n.language) : u.name;
        const busy = isBusy(u);
        const err = getFailed(u);
        return (
          <div
            key={`${u.kind ?? "plugin"}:${u.id}`}
            className="flex flex-col gap-1 rounded-xl bg-card p-4 ring-1 ring-foreground/10"
          >
            <div className="flex items-center justify-between gap-3">
              <div className="min-w-0">
                <p className="text-sm font-medium break-words">{name}</p>
                <p className="font-mono text-xs text-muted-foreground">
                  v{u.installed_version} → v{u.available_version}
                </p>
              </div>
              <Button size="sm" disabled={!!busy} onClick={() => void runUpdate(u, name)}>
                {busy ? <Loader2 className="animate-spin" /> : <RefreshCw />}{" "}
                {t(busy ? "plugins.store.updating" : "plugins.store.update")}
              </Button>
            </div>
            {busy && (
              <div className="h-1 w-full animate-pulse rounded bg-primary/50" role="progressbar" aria-busy="true" />
            )}
            {err && (
              <p role="alert" className="text-xs break-words text-destructive">
                {err}
              </p>
            )}
          </div>
        );
      })}
    </>
  );
}
