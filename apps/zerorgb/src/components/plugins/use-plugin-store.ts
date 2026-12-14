import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  errorMessage,
  fetchPlugins,
  onStoreEvent,
  storeErrorKind,
  storeIndex,
  storeInstall,
  storeInstalled,
  storeUninstall,
} from "@/lib/api";
import { notify } from "@/lib/notify";
import { refreshCatalog } from "@/lib/i18n";
import { refreshDevices } from "@/store/app-store";
import type { PluginSummary, StoreIndexView, StoreInstalled } from "@/types/api";
import { storeErrorText } from "./store-utils";

export type Busy = "install" | "update" | "uninstall";

/** State shared by the Installed / Store / Updates tabs of the plugins page. */
export function usePluginStore() {
  const { t } = useTranslation();
  const [plugins, setPlugins] = useState<PluginSummary[]>([]);
  const [sources, setSources] = useState<StoreInstalled[]>([]);
  const [view, setView] = useState<StoreIndexView | null>(null);
  const [loading, setLoading] = useState(false);
  /** Why the index could not be loaded (translated), null when it loaded. */
  const [indexError, setIndexError] = useState<{ kind: string; text: string } | null>(null);
  const [busy, setBusy] = useState<Record<string, Busy>>({});
  /** Last install / uninstall error per plugin id. */
  const [failed, setFailed] = useState<Record<string, string>>({});
  const alive = useRef(true);

  const loadLocal = useCallback(async () => {
    const [p, s] = await Promise.all([fetchPlugins(), storeInstalled()]);
    if (!alive.current) return;
    setPlugins(p);
    setSources(s);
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
        const kind = storeErrorKind(e);
        if (!refresh && kind === "not_found") {
          // Nothing cached yet: fetch once.
          await loadIndex(true);
          return;
        }
        if (alive.current) setIndexError({ kind, text: storeErrorText(t, e) });
      } finally {
        if (alive.current) setLoading(false);
      }
    },
    [t],
  );

  useEffect(() => {
    alive.current = true;
    void loadLocal().catch((e) => notify.error(errorMessage(e)));
    void loadIndex(false);
    const unlisten = onStoreEvent(() => void loadIndex(false));
    return () => {
      alive.current = false;
      void unlisten.then((u) => u());
    };
  }, [loadLocal, loadIndex]);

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
        setFailed((f) => ({ ...f, [id]: storeErrorText(t, e) }));
      } finally {
        setBusy(({ [id]: _drop, ...rest }) => rest);
      }
    },
    [afterChange, t],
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

  return {
    plugins,
    sources,
    view,
    loading,
    indexError,
    busy,
    failed,
    install,
    uninstall,
    loadIndex,
    loadLocal,
    afterChange,
  };
}

export type PluginStore = ReturnType<typeof usePluginStore>;
