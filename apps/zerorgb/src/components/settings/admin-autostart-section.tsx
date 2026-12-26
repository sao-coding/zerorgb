import { useEffect, useState } from "react";
import { RefreshCw, Shield, ShieldCheck } from "lucide-react";
import { useTranslation } from "react-i18next";
import { SectionCard } from "@/components/section-card";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { formatApiError, getAdminAutostartStatus, relaunchAsAdmin, setAutostart, setRunAsAdmin } from "@/lib/api";
import { notify } from "@/lib/notify";
import { useAppStore } from "@/store/app-store";
import type { AdminAutostartStatus } from "@/types/api";

const DEFAULT_STATUS: AdminAutostartStatus = {
  is_elevated: false,
  run_as_admin: false,
  autostart_enabled: false,
  autostart_method: "none",
};

export function AdminAutostartSection() {
  const { t } = useTranslation();
  const elevation = useAppStore((s) => s.platform.elevation);
  const [status, setStatus] = useState<AdminAutostartStatus>(DEFAULT_STATUS);
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let active = true;
    void getAdminAutostartStatus()
      .then((s) => {
        if (!active) return;
        setStatus(s);
        setLoaded(true);
      })
      .catch((e) => active && notify.error(formatApiError(e, t)));
    return () => {
      active = false;
    };
  }, [t]);

  const handleRunAsAdmin = async (enabled: boolean) => {
    setBusy(true);
    try {
      const next = await setRunAsAdmin(enabled);
      setStatus(next);
    } catch (e) {
      notify.error(formatApiError(e, t));
    } finally {
      setBusy(false);
    }
  };

  const handleAutostart = async (enabled: boolean) => {
    setBusy(true);
    try {
      const next = await setAutostart(enabled);
      setStatus(next);
    } catch (e) {
      notify.error(formatApiError(e, t));
    } finally {
      setBusy(false);
    }
  };

  const handleRelaunch = async () => {
    setBusy(true);
    try {
      await relaunchAsAdmin();
      const next = await getAdminAutostartStatus();
      setStatus(next);
    } catch (e) {
      notify.error(formatApiError(e, t));
    } finally {
      setBusy(false);
    }
  };

  const elevationBadge = status.is_elevated ? (
    <Badge variant="outline" className="gap-1.5">
      <span className="size-1.5 rounded-full bg-emerald-500" />
      {t("settings.adminAutostart.statusElevated")}
    </Badge>
  ) : (
    <Badge variant="secondary">{t("settings.adminAutostart.statusStandard")}</Badge>
  );

  return (
    <SectionCard
      title={elevation ? t("settings.adminAutostart.title") : t("settings.categories.startup")}
      description={elevation ? t("settings.adminAutostart.description") : undefined}
      actions={elevation ? elevationBadge : undefined}
    >
      <div className="flex flex-col gap-4">
        {elevation && (
          <div className="flex items-center justify-between gap-4">
            <div className="space-y-0.5">
              <Label htmlFor="run-as-admin-switch" className="flex items-center gap-1.5">
                {status.is_elevated ? (
                  <ShieldCheck className="size-3.5 text-emerald-500" />
                ) : (
                  <Shield className="size-3.5 text-muted-foreground" />
                )}
                {t("settings.adminAutostart.runAsAdmin")}
              </Label>
              <p className="text-xs text-muted-foreground">{t("settings.adminAutostart.runAsAdminDescription")}</p>
            </div>
            <Switch
              id="run-as-admin-switch"
              checked={status.run_as_admin}
              disabled={!loaded || busy}
              onCheckedChange={(v) => void handleRunAsAdmin(v)}
            />
          </div>
        )}

        {elevation && status.run_as_admin && !status.is_elevated && (
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-md border border-border bg-muted/40 px-3 py-2">
            <p className="text-xs text-muted-foreground">{t("settings.adminAutostart.relaunchHint")}</p>
            <Button variant="outline" size="sm" disabled={busy} onClick={() => void handleRelaunch()}>
              <RefreshCw /> {t("settings.adminAutostart.relaunchNow")}
            </Button>
          </div>
        )}

        <div className="flex items-center justify-between gap-4">
          <div className="space-y-0.5">
            <Label htmlFor="autostart-switch">{t("settings.adminAutostart.autostart")}</Label>
            <p className="text-xs text-muted-foreground">
              {t("settings.adminAutostart.autostartDescription")}
              {elevation && status.autostart_enabled && status.autostart_method !== "none" && (
                <>
                  {" "}
                  (
                  {status.autostart_method === "scheduled_task"
                    ? t("settings.adminAutostart.methodTask")
                    : t("settings.adminAutostart.methodRegistry")}
                  )
                </>
              )}
            </p>
          </div>
          <Switch
            id="autostart-switch"
            checked={status.autostart_enabled}
            disabled={!loaded || busy}
            onCheckedChange={(v) => void handleAutostart(v)}
          />
        </div>
      </div>
    </SectionCard>
  );
}
