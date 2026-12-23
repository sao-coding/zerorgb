import { cn } from "cn";
import { PAGE_MAX_W } from "@/lib/layout";
import { createFileRoute } from "@tanstack/react-router";
import { RefreshCw } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { notify } from "@/lib/notify";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { PageHeader } from "@/components/layout/page-header";
import { DesignsTab } from "@/components/plugins/designs-tab";
import { InstalledTab } from "@/components/plugins/installed-tab";
import { StoreTab } from "@/components/plugins/store-tab";
import { UpdatesTab } from "@/components/plugins/updates-tab";
import { usePluginStore } from "@/components/plugins/use-plugin-store";
import { WidgetsTab } from "@/components/plugins/widgets-tab";
import { errorMessage, execute } from "@/lib/api";
import { refreshCatalog } from "@/lib/i18n";
import { refreshDevices } from "@/store/app-store";

type Tab = "installed" | "store" | "widgets" | "designs" | "updates";

export const Route = createFileRoute("/plugins")({
  component: PluginsPage,
  validateSearch: (search: Record<string, unknown>): { tab?: "store" } =>
    search.tab === "store" ? { tab: "store" } : {},
});

function PluginsPage() {
  const { t } = useTranslation();
  const store = usePluginStore();
  const [tab, setTab] = useState<Tab>(Route.useSearch().tab ?? "installed");
  const updateCount = store.view?.updates.length ?? 0;
  const recommended = store.view?.recommendations.length ?? 0;

  const reload = () =>
    execute({ cmd: "reload_plugins" })
      .then(() => {
        void store.loadLocal();
        void refreshDevices();
        void refreshCatalog();
      })
      .catch((e) => notify.error(errorMessage(e)));

  return (
    <>
      <PageHeader
        title={t("nav.plugins")}
        subtitle={t("plugins.count", { count: store.plugins.length })}
        actions={
          <>
            {tab !== "installed" && (
              <Button size="sm" variant="outline" disabled={store.loading} onClick={() => void store.loadIndex(true)}>
                <RefreshCw className={store.loading ? "animate-spin" : undefined} /> {t("plugins.store.refresh")}
              </Button>
            )}
            <Button size="sm" variant="outline" onClick={reload}>
              <RefreshCw /> {t("plugins.reload")}
            </Button>
          </>
        }
      />
      <div className="flex-1 overflow-y-auto">
        <div className={cn("mx-auto flex w-full flex-col gap-4 p-6", PAGE_MAX_W)}>
          <Tabs value={tab} onValueChange={(v) => setTab(v as Tab)}>
            <TabsList>
              <TabsTrigger value="installed">{t("plugins.tabs.installed")}</TabsTrigger>
              <TabsTrigger value="store">
                {t("plugins.tabs.store")}
                {recommended > 0 && (
                  <Badge variant="outline" className="ml-1.5" aria-label={t("plugins.store.recommended")}>
                    {recommended}
                  </Badge>
                )}
              </TabsTrigger>
              <TabsTrigger value="widgets">{t("plugins.tabs.widgets")}</TabsTrigger>
              <TabsTrigger value="designs">{t("plugins.tabs.designs")}</TabsTrigger>
              <TabsTrigger value="updates">
                {t("plugins.tabs.updates")}
                {updateCount > 0 && (
                  <Badge className="ml-1.5" aria-label={t("plugins.store.updatesBadge", { count: updateCount })}>
                    {updateCount}
                  </Badge>
                )}
              </TabsTrigger>
            </TabsList>
            <TabsContent value="installed" className="flex flex-col gap-4 pt-2">
              <InstalledTab store={store} />
            </TabsContent>
            <TabsContent value="store" className="flex flex-col gap-4 pt-2">
              <StoreTab store={store} />
            </TabsContent>
            <TabsContent value="widgets" className="flex flex-col gap-4 pt-2">
              <WidgetsTab store={store} />
            </TabsContent>
            <TabsContent value="designs" className="flex flex-col gap-4 pt-2">
              <DesignsTab store={store} />
            </TabsContent>
            <TabsContent value="updates" className="flex flex-col gap-4 pt-2">
              <UpdatesTab store={store} />
            </TabsContent>
          </Tabs>
        </div>
      </div>
    </>
  );
}
