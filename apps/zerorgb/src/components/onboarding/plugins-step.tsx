import { Link } from "@tanstack/react-router";
import { Download, Loader2, RefreshCw, Store, TriangleAlert } from "lucide-react";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { PluginDetail } from "@/components/plugins/plugin-detail";
import { StoreCard } from "@/components/plugins/store-card";
import { entryName } from "@/components/plugins/store-utils";
import type { PluginStore } from "@/components/plugins/use-plugin-store";
import { EmptyState, SectionCard } from "@/components/section-card";
import { Button, buttonVariants } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { installTargets, mergePlan } from "@/lib/onboarding";
import type { StoreEntry } from "@/types/api";

/** Plugins listed in this session, so installed ones stay visible after leaving the step. */
const remembered: { ids: string[] } = { ids: [] };

export function PluginsStep({
  store,
  scanning,
  hasDevices,
  onRescan,
  onLater,
}: {
  store: PluginStore;
  scanning: boolean;
  /** A driven or recognised device is present. */
  hasDevices: boolean;
  onRescan: () => void;
  onLater: () => void;
}) {
  const { t, i18n } = useTranslation();
  const view = store.view;
  const [plan, setPlan] = useState<{ view: typeof view; ids: string[] }>({ view: null, ids: remembered.ids });
  const [unchecked, setUnchecked] = useState<ReadonlySet<string>>(new Set());
  const [batch, setBatch] = useState<{ done: number; total: number } | null>(null);
  const [openId, setOpenId] = useState<string | null>(null);

  if (view && view !== plan.view) {
    const ids = mergePlan(plan.ids, view);
    setPlan({ view, ids });
  }

  useEffect(() => {
    remembered.ids = plan.ids;
  }, [plan.ids]);

  const entries = plan.ids.flatMap((id) => view?.entries.find((e) => e.id === id) ?? []);
  const targets = installTargets(entries, unchecked);
  const working = batch !== null || Object.keys(store.busy).length > 0;
  const detail = view?.entries.find((e) => e.id === openId) ?? null;
  const install = (e: StoreEntry, update = false) => store.install(e.id, entryName(e, i18n.language), update);

  const installAll = async () => {
    for (const [done, e] of targets.entries()) {
      setBatch({ done, total: targets.length });
      // One at a time: the store writes one record file.
      // oxlint-disable-next-line no-await-in-loop
      await install(e);
    }
    setBatch(null);
  };

  const toggle = (id: string, on: boolean) => {
    const next = new Set(unchecked);
    if (on) next.delete(id);
    else next.add(id);
    setUnchecked(next);
  };

  const storeLink = (
    <Link to="/plugins" search={{ tab: "store" }} className={buttonVariants({ variant: "outline", size: "sm" })}>
      <Store /> {t("onboarding.openStore")}
    </Link>
  );
  const rescanButton = (
    <Button size="sm" variant="outline" disabled={scanning} onClick={onRescan}>
      <RefreshCw /> {t("onboarding.rescan")}
    </Button>
  );

  if (scanning && !view) {
    return (
      <p role="status" className="flex items-center gap-2 text-sm text-muted-foreground">
        <Loader2 className="size-4 animate-spin" /> {t("onboarding.detect.scanning")}
      </p>
    );
  }

  if (!view) {
    return (
      <div role="alert" className="flex flex-col gap-3 rounded-xl border bg-card p-4 text-sm">
        <div className="flex gap-2">
          <TriangleAlert className="mt-0.5 size-4 shrink-0 text-muted-foreground" />
          <div className="min-w-0">
            <p className="font-medium">{t("plugins.store.unavailable")}</p>
            {store.indexError && <p className="text-xs break-words text-muted-foreground">{store.indexError.text}</p>}
            <p className="text-xs text-muted-foreground">{t("onboarding.plugins.offlineHint")}</p>
          </div>
        </div>
        <div className="flex flex-wrap gap-2">
          <Button size="sm" disabled={store.loading} onClick={onRescan}>
            <RefreshCw /> {t("plugins.store.retry")}
          </Button>
          <Button size="sm" variant="outline" onClick={onLater}>
            {t("onboarding.later")}
          </Button>
        </div>
      </div>
    );
  }

  return (
    <>
      {view.refresh_error && <p className="text-xs text-muted-foreground">{t("plugins.store.offline")}</p>}
      {entries.length === 0 ? (
        <>
          <EmptyState
            title={t(hasDevices ? "onboarding.plugins.nothing" : "onboarding.noDevices")}
            hint={hasDevices ? undefined : t("onboarding.vendorTip")}
          />
          {!hasDevices && (
            <div className="flex flex-wrap justify-center gap-2">
              {rescanButton}
              {storeLink}
            </div>
          )}
        </>
      ) : (
        <SectionCard
          title={t("onboarding.plugins.title")}
          description={t("onboarding.plugins.hint")}
          bodyClassName="gap-3"
        >
          {entries.map((e) => (
            <div key={e.id} className="flex items-start gap-3">
              <Switch
                className="mt-5"
                aria-label={t("onboarding.plugins.include", { name: entryName(e, i18n.language) })}
                checked={!unchecked.has(e.id)}
                disabled={working}
                onCheckedChange={(on) => toggle(e.id, on)}
              />
              <div className="flex min-w-0 flex-1 flex-col gap-1">
                <p className="text-xs break-words text-muted-foreground">
                  {t("plugins.store.detected", { devices: e.matched_devices.map((d) => d.name).join(", ") })}
                </p>
                <StoreCard
                  entry={e}
                  busy={store.busy[e.id]}
                  error={store.failed[e.id]}
                  disabled={working}
                  onInstall={(update) => void install(e, update)}
                  onOpen={() => setOpenId(e.id)}
                />
              </div>
            </div>
          ))}
          <div className="flex flex-wrap items-center gap-3">
            <Button disabled={working || targets.length === 0} onClick={() => void installAll()}>
              {batch ? <Loader2 className="animate-spin" /> : <Download />}
              {batch
                ? t("onboarding.plugins.progress", { current: batch.done + 1, total: batch.total })
                : t("onboarding.plugins.installAll", { count: targets.length })}
            </Button>
          </div>
        </SectionCard>
      )}
      <PluginDetail
        entry={detail}
        busy={detail ? store.busy[detail.id] : undefined}
        error={detail ? store.failed[detail.id] : undefined}
        onClose={() => setOpenId(null)}
        onInstall={(update) => detail && !working && void install(detail, update)}
      />
    </>
  );
}
