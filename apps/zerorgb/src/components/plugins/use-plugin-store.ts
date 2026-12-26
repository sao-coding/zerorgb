import { useCallback, useEffect, useRef, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import { useTranslation } from "react-i18next";
import {
  apiErrorKey,
  errorMessage,
  fetchPlugins,
  importPackageZip,
  listLocalDesigns,
  onStoreEvent,
  storeIndex,
  storeInstall,
  storeInstallDesign,
  storeInstallWidget,
  storeInstalled,
  storeUninstall,
  storeUninstallDesign,
  storeUninstallWidget,
} from "@/lib/api";
import { exportHtmlWidget, listHtmlWidgets, type HtmlWidgetSummary } from "@/lib/html-widgets";
import { notify } from "@/lib/notify";
import { refreshCatalog } from "@/lib/i18n";
import { refreshDevices } from "@/store/app-store";
import type { LocalDesignSummary, PluginSummary, StoreIndexView, StoreInstalled } from "@/types/api";

export type Busy = "install" | "update" | "uninstall";

/** State shared by the Installed / Store / Widgets / Designs / Updates tabs of the Store page. */
export function usePluginStore({ autoLoad = true }: { autoLoad?: boolean } = {}) {
  const { t } = useTranslation();
  const [plugins, setPlugins] = useState<PluginSummary[]>([]);
  const [sources, setSources] = useState<StoreInstalled[]>([]);
  const [localWidgets, setLocalWidgets] = useState<HtmlWidgetSummary[]>([]);
  const [localDesigns, setLocalDesigns] = useState<LocalDesignSummary[]>([]);
  const [view, setView] = useState<StoreIndexView | null>(null);
  const [loading, setLoading] = useState(false);
  /** Why the index could not be loaded (translated), null when it loaded. */
  const [indexError, setIndexError] = useState<{ notConfigured: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState<Record<string, Busy>>({});
  const [packageBusy, setPackageBusy] = useState<Record<string, Busy>>({});
  /** Last install / uninstall error per plugin id. */
  const [failed, setFailed] = useState<Record<string, string>>({});
  const [packageFailed, setPackageFailed] = useState<Record<string, string>>({});
  const alive = useRef(true);

  const loadLocal = useCallback(async () => {
    const [p, s, w, d] = await Promise.all([
      fetchPlugins(),
      storeInstalled(),
      listHtmlWidgets().catch(() => [] as HtmlWidgetSummary[]),
      listLocalDesigns().catch(() => [] as LocalDesignSummary[]),
    ]);
    if (!alive.current) return;
    setPlugins(p);
    setSources(s);
    setLocalWidgets(w);
    setLocalDesigns(d);
  }, []);

  /** `refresh` fetches a new index (network); otherwise the verified cache is used. */
  const loadIndex = useCallback(
    async (refresh: boolean) => {
      setLoading(true);
      try {
        const v = await storeIndex(refresh);
        if (!alive.current) return;
        setView(v);
        setIndexError(null);
      } catch (e) {
        const key = apiErrorKey(e);
        if (!refresh && key === "errors.store.not_found") {
          // Nothing cached yet: fetch once.
          await loadIndex(true);
          return;
        }
        if (alive.current) {
          setIndexError({
            notConfigured: key === "errors.store.not_configured",
            text: errorMessage(e),
          });
        }
      } finally {
        if (alive.current) setLoading(false);
      }
    },
    [],
  );

  useEffect(() => {
    alive.current = true;
    void loadLocal().catch((e) => notify.error(errorMessage(e)));
    if (autoLoad) void loadIndex(false);
    const unlisten = onStoreEvent(() => void loadIndex(false));
    return () => {
      alive.current = false;
      void unlisten.then((u) => u());
    };
  }, [loadLocal, loadIndex, autoLoad]);

  const afterChange = useCallback(async () => {
    await loadLocal().catch(() => {});
    await loadIndex(false);
    void refreshDevices();
    void refreshCatalog();
  }, [loadLocal, loadIndex]);

  const run = useCallback(
    async (id: string, kind: Busy, action: () => Promise<unknown>, done: string) => {
      setBusy((b) => ({ ...b, [id]: kind }));
      setFailed(({ [id]: _drop, ...rest }) => rest);
      try {
        await action();
        notify.success(done);
        await afterChange();
      } catch (e) {
        setFailed((f) => ({ ...f, [id]: errorMessage(e) }));
      } finally {
        setBusy(({ [id]: _drop, ...rest }) => rest);
      }
    },
    [afterChange],
  );

  const runPackage = useCallback(
    async (pkgKey: string, kind: Busy, action: () => Promise<string>) => {
      setPackageBusy((b) => ({ ...b, [pkgKey]: kind }));
      setPackageFailed(({ [pkgKey]: _drop, ...rest }) => rest);
      try {
        const doneMsg = await action();
        notify.success(doneMsg);
        await afterChange();
      } catch (e) {
        setPackageFailed((f) => ({ ...f, [pkgKey]: errorMessage(e) }));
      } finally {
        setPackageBusy(({ [pkgKey]: _drop, ...rest }) => rest);
      }
    },
    [afterChange],
  );

  const install = (id: string, name: string, update = false) =>
    run(
      id,
      update ? "update" : "install",
      () => storeInstall(id),
      t(update ? "plugins.store.updated" : "plugins.store.installed", { name }),
    );
  const uninstall = (id: string, name: string) =>
    run(id, "uninstall", () => storeUninstall(id), t("plugins.store.uninstalled", { name }));

  const installWidget = (id: string, name: string, update = false) =>
    runPackage(`widget:${id}`, update ? "update" : "install", async () => {
      await storeInstallWidget(id);
      return t(update ? "plugins.store.updated" : "plugins.store.installed", { name });
    });

  const uninstallWidget = (id: string, name: string) =>
    runPackage(`widget:${id}`, "uninstall", async () => {
      await storeUninstallWidget(id);
      return t("plugins.store.uninstalled", { name });
    });

  const installDesign = (id: string, name: string, update = false) =>
    runPackage(`design:${id}`, update ? "update" : "install", async () => {
      const outcome = await storeInstallDesign(id);
      if (outcome.installed_widgets.length > 0) {
        return t("plugins.store.installedDesignWithWidgets", {
          name,
          widgets: outcome.installed_widgets.join(", "),
        });
      }
      return t(update ? "plugins.store.updated" : "plugins.store.installed", { name });
    });

  const uninstallDesign = (id: string, name: string) =>
    runPackage(`design:${id}`, "uninstall", async () => {
      await storeUninstallDesign(id);
      return t("plugins.store.uninstalled", { name });
    });

  const importZip = async () => {
    try {
      const file = await open({
        multiple: false,
        directory: false,
        filters: [{ name: "ZIP", extensions: ["zip"] }],
      });
      if (typeof file !== "string") return;
      const res = await importPackageZip(file);
      notify.success(t("displays.html.imported", { name: res.name }));
      await afterChange();
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  const exportWidget = async (id: string) => {
    try {
      const dest = await save({
        defaultPath: `${id}.zip`,
        filters: [{ name: "ZIP", extensions: ["zip"] }],
      });
      if (!dest) return;
      await exportHtmlWidget(id, dest);
      notify.success(t("displays.html.exported"));
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  return {
    plugins,
    sources,
    localWidgets,
    localDesigns,
    view,
    loading,
    indexError,
    busy,
    failed,
    packageBusy,
    packageFailed,
    install,
    uninstall,
    installWidget,
    uninstallWidget,
    installDesign,
    uninstallDesign,
    importZip,
    exportWidget,
    loadIndex,
    loadLocal,
    afterChange,
  };
}

export type PluginStore = ReturnType<typeof usePluginStore>;
