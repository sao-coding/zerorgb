import { Loader2, RefreshCw, Trash2 } from "lucide-react";
import { useState } from "react";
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
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { useTp } from "@/lib/i18n";
import type { PluginSummary } from "@/types/api";
import { PermissionBadges } from "./permission-badges";
import type { PluginStore } from "./use-plugin-store";

export function InstalledTab({ store }: { store: PluginStore }) {
  const { t } = useTranslation();
  const tp = useTp();
  const [confirm, setConfirm] = useState<{ id: string; name: string } | null>(null);
  const sourceOf = (p: PluginSummary) => store.sources.find((s) => s.path === p.path);
  const updateOf = (id: string) => store.view?.updates.find((u) => u.id === id);

  if (store.plugins.length === 0) return <EmptyState title={t("plugins.empty")} />;
  return (
    <>
      {store.plugins.map((p) => {
        const src = sourceOf(p);
        const update = updateOf(p.id);
        const busy = store.busy[p.id];
        const name = tp(p.id, "plugin.name", p.name || p.id);
        return (
          <Card key={p.path} size="sm" className={p.error ? "ring-1 ring-destructive" : undefined}>
            <CardHeader>
              <CardTitle className="flex flex-wrap items-center gap-2">
                {name}
                <span className="text-xs font-normal text-muted-foreground">
                  v{p.version} · API {p.api}
                </span>
                {src && <Badge variant="outline">{t(`plugins.source.${src.source}`)}</Badge>}
                {p.error ? (
                  <Badge variant="destructive">{t("common.error")}</Badge>
                ) : (
                  <Badge variant="secondary">{t("plugins.loaded")}</Badge>
                )}
                <span className="ml-auto flex items-center gap-2">
                  {update && (
                    <Button size="sm" disabled={!!busy} onClick={() => void store.install(p.id, name, true)}>
                      {busy === "update" ? <Loader2 className="animate-spin" /> : <RefreshCw />}{" "}
                      {t("plugins.store.updateTo", { version: update.available_version })}
                    </Button>
                  )}
                  {src?.can_uninstall && (
                    <Button
                      size="sm"
                      variant="outline"
                      disabled={!!busy}
                      onClick={() => setConfirm({ id: p.id, name })}
                    >
                      {busy === "uninstall" ? <Loader2 className="animate-spin" /> : <Trash2 />}{" "}
                      {t("plugins.store.uninstall")}
                    </Button>
                  )}
                </span>
              </CardTitle>
            </CardHeader>
            <CardContent className="flex flex-col gap-1 text-xs text-muted-foreground">
              {p.error && <p className="text-destructive">{p.error}</p>}
              {store.failed[p.id] && <p className="text-destructive">{store.failed[p.id]}</p>}
              <p className="font-mono break-all">{p.path}</p>
              <PermissionBadges permissions={p.permissions} />
              {src?.source === "bundled" && <p>{t("plugins.store.bundledHint")}</p>}
            </CardContent>
          </Card>
        );
      })}
      <AlertDialog open={confirm !== null} onOpenChange={(o) => !o && setConfirm(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>{t("plugins.store.uninstallTitle", { name: confirm?.name })}</AlertDialogTitle>
            <AlertDialogDescription>{t("plugins.store.uninstallBody")}</AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>{t("common.cancel")}</AlertDialogCancel>
            <AlertDialogAction
              onClick={() => {
                if (confirm) void store.uninstall(confirm.id, confirm.name);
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
