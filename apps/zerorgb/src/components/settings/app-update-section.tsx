import { Download, ExternalLink, Loader2, RefreshCw, RotateCw, SkipForward } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { HtmlEngineBanner } from "@/components/html-engine-banner";
import { SectionCard } from "@/components/section-card";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { useHtmlEngine } from "@/hooks/use-html-engine";
import {
  appUpdateCheck,
  appUpdateDownload,
  appUpdateInfo,
  appUpdateInstall,
  appUpdateSkip,
  errorMessage,
  onAppUpdateAvailable,
  onAppUpdateProgress,
  storeErrorKind,
  storeGetSettings,
  storeSetSettings,
} from "@/lib/api";
import { notify } from "@/lib/notify";
import type { AppUpdateInfo, AvailableUpdate, StoreSettingsView } from "@/types/api";

type Phase = "idle" | "checking" | "downloading" | "installing";

/** Settings card "App updates": current version, check now, auto check, download and install. */
export function AppUpdateSection() {
  const { t } = useTranslation();
  const [info, setInfo] = useState<AppUpdateInfo | null>(null);
  const [settings, setSettings] = useState<StoreSettingsView | null>(null);
  const [phase, setPhase] = useState<Phase>("idle");
  const [update, setUpdate] = useState<AvailableUpdate | null>(null);
  const [checked, setChecked] = useState(false);
  const [progress, setProgress] = useState<{ downloaded: number; total: number | null } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const engine = useHtmlEngine();

  useEffect(() => {
    let alive = true;
    const unlisten: Array<Promise<() => void>> = [];
    void appUpdateInfo()
      .then((i) => alive && setInfo(i))
      .catch(() => {});
    void storeGetSettings()
      .then((s) => alive && setSettings(s))
      .catch(() => {});
    unlisten.push(
      onAppUpdateProgress((p) => alive && setProgress(p)),
      // The startup check found something while this card is open.
      onAppUpdateAvailable((u) => alive && (setUpdate(u), setChecked(true))),
    );
    return () => {
      alive = false;
      unlisten.forEach((u) => void u.then((f) => f()));
    };
  }, []);

  const fail = useCallback(
    (e: unknown) => {
      const kind = storeErrorKind(e);
      setError(t(`settings.appUpdate.errors.${kind}`, { defaultValue: errorMessage(e) }));
    },
    [t],
  );

  const check = async () => {
    setPhase("checking");
    setError(null);
    try {
      setUpdate(await appUpdateCheck());
      setChecked(true);
    } catch (e) {
      fail(e);
    } finally {
      setPhase("idle");
    }
  };

  const download = async () => {
    setPhase("downloading");
    setProgress(null);
    setError(null);
    try {
      setUpdate(await appUpdateDownload());
    } catch (e) {
      fail(e);
    } finally {
      setPhase("idle");
    }
  };

  const install = async () => {
    setPhase("installing");
    setError(null);
    try {
      await appUpdateInstall();
    } catch (e) {
      fail(e);
      setPhase("idle");
    }
  };

  const setAuto = async (v: boolean) => {
    if (!settings) return;
    try {
      await storeSetSettings({
        check_updates_on_startup: settings.check_updates_on_startup,
        index_url: settings.index_url,
        auto_check_app_updates: v,
      });
      setSettings({ ...settings, auto_check_app_updates: v });
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  const skipVersion = async (version: string | null) => {
    try {
      await appUpdateSkip(version);
      setInfo((prev) => (prev ? { ...prev, skipped_version: version } : prev));
      if (version) {
        setUpdate(null);
      }
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  const configured = info?.configured ?? false;
  const portable = info?.portable ?? false;
  const percent = progress?.total ? Math.min(100, Math.round((progress.downloaded / progress.total) * 100)) : null;

  return (
    <SectionCard
      title={t("settings.appUpdate.title")}
      description={t("settings.appUpdate.description")}
      actions={
        <Button size="sm" variant="outline" disabled={!configured || phase !== "idle"} onClick={() => void check()}>
          {phase === "checking" ? <Loader2 className="animate-spin" /> : <RefreshCw />} {t("settings.appUpdate.check")}
        </Button>
      }
    >
      <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-1 text-sm">
        <dt className="text-muted-foreground">{t("settings.appUpdate.current")}</dt>
        <dd className="font-mono">{info?.current_version ?? "—"}</dd>
        <dt className="text-muted-foreground">{t("settings.appUpdate.install")}</dt>
        <dd>{info ? t(portable ? "settings.appUpdate.portable" : "settings.appUpdate.installed") : "—"}</dd>
      </dl>

      {info && !configured && <p className="text-sm text-muted-foreground">{t("settings.appUpdate.notConfigured")}</p>}

      <div className="flex items-center justify-between gap-4">
        <div className="space-y-0.5">
          <Label htmlFor="app-update-auto">{t("settings.appUpdate.auto")}</Label>
          <p className="text-xs text-muted-foreground">{t("settings.appUpdate.autoDescription")}</p>
        </div>
        <Switch
          id="app-update-auto"
          checked={settings?.auto_check_app_updates ?? true}
          disabled={!settings || !configured}
          onCheckedChange={(v) => void setAuto(v)}
        />
      </div>

      {info?.skipped_version && !update && (
        <div className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted-foreground">
          <span>{t("settings.appUpdate.skippedNotice", { version: info.skipped_version })}</span>
          <Button variant="ghost" size="sm" onClick={() => void skipVersion(null)}>
            {t("settings.appUpdate.clearSkipped")}
          </Button>
        </div>
      )}

      {configured && checked && !update && (
        <p className="text-sm text-muted-foreground">{t("settings.appUpdate.upToDate")}</p>
      )}

      {update && (
        <div className="flex flex-col gap-2 rounded-lg border border-border p-3">
          <p className="text-sm font-medium">
            {t("settings.appUpdate.available", { version: update.version })}
            {update.date ? (
              <span className="ml-2 text-xs font-normal text-muted-foreground">{update.date.slice(0, 10)}</span>
            ) : null}
          </p>
          {update.notes ? (
            <pre className="max-h-40 overflow-auto text-xs whitespace-pre-wrap text-muted-foreground">
              {update.notes}
            </pre>
          ) : (
            <p className="text-xs text-muted-foreground">{t("settings.appUpdate.noNotes")}</p>
          )}
          {portable ? (
            <>
              <p className="text-xs text-muted-foreground">{t("settings.appUpdate.portableHint")}</p>
              <div className="flex flex-wrap items-center gap-2">
                <a
                  href={update.release_url}
                  target="_blank"
                  rel="noreferrer"
                  className="inline-flex w-fit items-center gap-1.5 text-sm underline underline-offset-4"
                >
                  <ExternalLink className="size-3.5" /> {t("settings.appUpdate.releasePage")}
                </a>
                <Button size="sm" variant="ghost" onClick={() => void skipVersion(update.version)}>
                  <SkipForward /> {t("settings.appUpdate.skipVersion")}
                </Button>
              </div>
            </>
          ) : update.downloaded ? (
            <div className="flex flex-wrap items-center gap-3">
              <p className="text-xs text-muted-foreground">{t("settings.appUpdate.restartHint")}</p>
              <Button size="sm" disabled={phase === "installing"} onClick={() => void install()}>
                {phase === "installing" ? <Loader2 className="animate-spin" /> : <RotateCw />}{" "}
                {t("settings.appUpdate.installRestart")}
              </Button>
            </div>
          ) : (
            <div className="flex flex-col gap-2">
              <div className="flex flex-wrap items-center gap-2">
                <Button size="sm" disabled={phase !== "idle"} onClick={() => void download()}>
                  {phase === "downloading" ? <Loader2 className="animate-spin" /> : <Download />}{" "}
                  {t("settings.appUpdate.download")}
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={phase !== "idle"}
                  onClick={() => void skipVersion(update.version)}
                >
                  <SkipForward /> {t("settings.appUpdate.skipVersion")}
                </Button>
              </div>
              {phase === "downloading" && (
                <div
                  className="flex items-center gap-2"
                  role="progressbar"
                  aria-valuenow={percent ?? undefined}
                  aria-valuemin={0}
                  aria-valuemax={100}
                >
                  <div className="h-1 flex-1 overflow-hidden rounded bg-muted">
                    <div
                      className={
                        percent === null
                          ? "h-full w-1/3 animate-pulse bg-primary/60"
                          : "h-full bg-primary/70 transition-[width]"
                      }
                      style={percent === null ? undefined : { width: `${percent}%` }}
                    />
                  </div>
                  <span className="w-10 text-right text-xs text-muted-foreground">
                    {percent === null ? "" : `${percent}%`}
                  </span>
                </div>
              )}
            </div>
          )}
        </div>
      )}

      {error && (
        <p role="alert" className="text-xs break-words text-destructive">
          {error}
        </p>
      )}

      {engine.status?.installed && engine.status.update_available && (
        <HtmlEngineBanner
          status={engine.status}
          downloading={engine.downloading}
          progress={engine.progress}
          onDownload={() => void engine.download()}
        />
      )}
    </SectionCard>
  );
}
