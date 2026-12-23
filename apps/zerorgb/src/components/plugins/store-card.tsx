import { Download, Loader2, RefreshCw, TriangleAlert } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type { StoreEntry } from "@/types/api";
import type { Busy } from "./use-plugin-store";
import { PermissionBadges } from "./permission-badges";
import { compatText, entryDescription, entryName, hex4 } from "./store-utils";

/** One store plugin: summary, state and the install / update action. */
export function StoreCard({
  entry,
  busy,
  error,
  onInstall,
  onOpen,
  disabled,
}: {
  entry: StoreEntry;
  busy?: Busy;
  error?: string;
  onInstall: (update: boolean) => void;
  onOpen: () => void;
  /** Block install / update, e.g. while a batch install is running. */
  disabled?: boolean;
}) {
  const { t, i18n } = useTranslation();
  const name = entryName(entry, i18n.language);
  const description = entryDescription(entry, i18n.language);
  const incompatible = compatText(t, entry.compat);
  const installedOk = entry.installed_version !== null && !entry.broken;
  const matched = entry.matched_devices.length;

  let action;
  if (busy) {
    action = (
      <Button size="sm" disabled>
        <Loader2 className="animate-spin" />{" "}
        {t(busy === "update" ? "plugins.store.updating" : "plugins.store.installing")}
      </Button>
    );
  } else if (entry.update_available && !incompatible) {
    action = (
      <Button size="sm" disabled={disabled} onClick={() => onInstall(true)}>
        <RefreshCw /> {t("plugins.store.update")}
      </Button>
    );
  } else if (installedOk) {
    action = <Badge variant="secondary">{t("plugins.store.installedBadge")}</Badge>;
  } else {
    action = (
      <Button size="sm" disabled={disabled || !!incompatible} onClick={() => onInstall(false)}>
        <Download /> {t(error ? "plugins.store.retry" : "plugins.store.install")}
      </Button>
    );
  }

  return (
    <div className="flex flex-col gap-2 rounded-xl bg-card p-4 text-card-foreground ring-1 ring-foreground/10">
      <div className="flex items-start justify-between gap-3">
        <div className="flex min-w-0 flex-col gap-0.5">
          <button
            type="button"
            onClick={onOpen}
            className="w-fit max-w-full text-left text-sm font-medium break-words hover:underline"
          >
            {name}
          </button>
          <p className="text-xs text-muted-foreground">
            v{entry.version}
            {entry.license ? ` · ${entry.license}` : ""}
            {entry.installed_version && entry.installed_version !== entry.version
              ? ` · ${t("plugins.store.installedVersion", { version: entry.installed_version })}`
              : ""}
          </p>
        </div>
        <div className="flex shrink-0 items-center gap-2">{action}</div>
      </div>
      {description && <p className="text-xs text-muted-foreground">{description}</p>}
      <div className="flex flex-wrap items-center gap-2">
        <PermissionBadges permissions={entry.permissions} />
        {matched > 0 && (
          <Badge
            variant="secondary"
            title={entry.matched_devices.map((d) => `${d.name} ${hex4(d.vid)}:${hex4(d.pid)}`).join("\n")}
          >
            {t("plugins.store.matched", { count: matched })}
          </Badge>
        )}
        {entry.broken && <Badge variant="destructive">{t("plugins.store.broken")}</Badge>}
      </div>
      {incompatible && (
        <p className="flex items-center gap-1.5 text-xs text-muted-foreground">
          <TriangleAlert className="size-3.5" /> {incompatible}
        </p>
      )}
      {busy && <div className="h-1 w-full animate-pulse rounded bg-primary/50" role="progressbar" aria-busy="true" />}
      {error && (
        <p role="alert" className="text-xs break-words text-destructive">
          {error}
        </p>
      )}
    </div>
  );
}
