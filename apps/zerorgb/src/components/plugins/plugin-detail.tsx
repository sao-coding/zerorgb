import { Download, Loader2, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { StoreEntry } from "@/types/api";
import type { Busy } from "./use-plugin-store";
import { compatText, entryDescription, entryName, formatBytes, hex4 } from "./store-utils";

/** Details of a store plugin, with the permissions it asks for shown before installing. */
export function PluginDetail({
  entry,
  busy,
  error,
  onClose,
  onInstall,
}: {
  entry: StoreEntry | null;
  busy?: Busy;
  error?: string;
  onClose: () => void;
  onInstall: (update: boolean) => void;
}) {
  const { t, i18n } = useTranslation();
  if (!entry) return <Dialog open={false} />;
  const incompatible = compatText(t, entry.compat);
  const installedOk = entry.installed_version !== null && !entry.broken;
  const update = entry.update_available;
  const canInstall = !incompatible && (!installedOk || update);
  const rows: [string, string][] = [
    [t("plugins.store.id"), entry.id],
    [t("plugins.store.version"), `v${entry.version}`],
    [t("plugins.store.license"), entry.license ?? "—"],
    [t("plugins.store.api"), entry.api],
    [t("plugins.store.minApp"), entry.min_app_version],
    [t("plugins.store.size"), formatBytes(entry.size)],
  ];
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-h-[85vh] overflow-y-auto sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>{entryName(entry, i18n.language)}</DialogTitle>
          <DialogDescription>
            {entryDescription(entry, i18n.language) || t("plugins.store.noDescription")}
          </DialogDescription>
        </DialogHeader>
        <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-1 text-xs">
          {rows.map(([k, v]) => (
            <div key={k} className="contents">
              <dt className="text-muted-foreground">{k}</dt>
              <dd className="font-mono break-all">{v}</dd>
            </div>
          ))}
        </dl>
        <section className="flex flex-col gap-1.5">
          <h4 className="text-xs font-medium">{t("plugins.store.permissions")}</h4>
          {entry.permissions.length === 0 ? (
            <p className="text-xs text-muted-foreground">{t("plugins.store.noPermissions")}</p>
          ) : (
            <ul className="flex flex-col gap-1 text-xs text-muted-foreground">
              {entry.permissions.map((p) => (
                <li key={p}>
                  <span className="font-mono text-foreground">{p}</span> —{" "}
                  {t(`plugins.permission.${p}`, { defaultValue: p })}
                </li>
              ))}
            </ul>
          )}
        </section>
        <section className="flex flex-col gap-1.5">
          <h4 className="text-xs font-medium">{t("plugins.store.devices")}</h4>
          <ul className="flex flex-col gap-0.5 font-mono text-xs text-muted-foreground">
            {entry.match.map((m, i) => (
              <li key={i}>
                {m.transport} {hex4(m.vid)}:{typeof m.pid === "number" ? hex4(m.pid) : m.pid}
                {m.interface !== undefined ? ` if${m.interface}` : ""}
                {m.display_name ? ` · ${m.display_name}` : ""}
              </li>
            ))}
          </ul>
          {entry.matched_devices.length > 0 && (
            <p className="text-xs text-foreground">
              {t("plugins.store.matchedList", { devices: entry.matched_devices.map((d) => d.name).join(", ") })}
            </p>
          )}
        </section>
        {incompatible && <p className="text-xs text-destructive">{incompatible}</p>}
        {error && (
          <p role="alert" className="text-xs break-words text-destructive">
            {error}
          </p>
        )}
        <DialogFooter>
          <Button variant="ghost" size="sm" onClick={onClose}>
            {t("common.close", { defaultValue: "Close" })}
          </Button>
          {canInstall && (
            <Button size="sm" disabled={!!busy} onClick={() => onInstall(update)}>
              {busy ? <Loader2 className="animate-spin" /> : update ? <RefreshCw /> : <Download />}{" "}
              {t(busy ? "plugins.store.installing" : update ? "plugins.store.update" : "plugins.store.install")}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
