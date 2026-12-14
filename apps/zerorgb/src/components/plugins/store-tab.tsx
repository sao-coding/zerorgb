import { Search, TriangleAlert } from "lucide-react";
import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { EmptyState, SectionCard } from "@/components/section-card";
import { Input } from "@/components/ui/input";
import type { StoreEntry } from "@/types/api";
import { PluginDetail } from "./plugin-detail";
import { StoreCard } from "./store-card";
import { StoreSettingsCard } from "./store-settings";
import { entryDescription, entryName } from "./store-utils";
import type { PluginStore } from "./use-plugin-store";

export function StoreTab({ store }: { store: PluginStore }) {
  const { t, i18n } = useTranslation();
  const [query, setQuery] = useState("");
  const [openId, setOpenId] = useState<string | null>(null);
  const view = store.view;

  const entries = useMemo(() => {
    const q = query.trim().toLowerCase();
    const all = view?.entries ?? [];
    if (!q) return all;
    return all.filter((e) =>
      [
        e.id,
        entryName(e, i18n.language),
        entryDescription(e, i18n.language),
        ...e.match.map((m) => m.display_name ?? ""),
      ]
        .join("\n")
        .toLowerCase()
        .includes(q),
    );
  }, [view, query, i18n.language]);

  const detail = view?.entries.find((e) => e.id === openId) ?? null;
  const card = (e: StoreEntry) => (
    <StoreCard
      key={e.id}
      entry={e}
      busy={store.busy[e.id]}
      error={store.failed[e.id]}
      onInstall={(update) => void store.install(e.id, entryName(e, i18n.language), update)}
      onOpen={() => setOpenId(e.id)}
    />
  );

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
      {view?.fetched_from_cache && (
        <p className="text-xs text-muted-foreground">
          {t("plugins.store.offline")}
          {view.refresh_error ? ` (${view.refresh_error})` : ""}
        </p>
      )}
      {view && view.recommendations.length > 0 && (
        <SectionCard title={t("plugins.store.recommended")} description={t("plugins.store.recommendedHint")}>
          <div className="flex flex-col gap-3">
            {view.recommendations.map((r) => (
              <div key={r.entry.id} className="flex flex-col gap-1">
                <p className="text-xs text-muted-foreground">
                  {t("plugins.store.detected", { devices: r.entry.matched_devices.map((d) => d.name).join(", ") })}
                </p>
                {card(r.entry)}
              </div>
            ))}
          </div>
        </SectionCard>
      )}
      {view && (
        <>
          <div className="relative">
            <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
            <Input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder={t("plugins.store.search")}
              aria-label={t("plugins.store.search")}
              className="pl-8"
            />
          </div>
          {entries.length === 0 ? <EmptyState title={t("plugins.store.noResults")} /> : entries.map(card)}
        </>
      )}
      {!view && !store.indexError && <p className="text-sm text-muted-foreground">{t("common.loading")}</p>}
      <StoreSettingsCard onSaved={() => void store.loadIndex(false)} />
      <PluginDetail
        entry={detail}
        busy={detail ? store.busy[detail.id] : undefined}
        error={detail ? store.failed[detail.id] : undefined}
        onClose={() => setOpenId(null)}
        onInstall={(update) => detail && void store.install(detail.id, entryName(detail, i18n.language), update)}
      />
    </>
  );
}
