import { Download, Loader2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import type { HtmlEngineProgress, HtmlEngineStatus } from "@/lib/html-widgets";

interface HtmlEngineBannerProps {
  status: HtmlEngineStatus | null;
  downloading: boolean;
  progress: HtmlEngineProgress | null;
  onDownload: () => void;
}

export function HtmlEngineBanner({ status, downloading, progress, onDownload }: HtmlEngineBannerProps) {
  const { t } = useTranslation();
  if (!status || (status.installed && !status.update_available)) return null;

  const percent = progress?.total ? Math.min(100, Math.round((progress.downloaded / progress.total) * 100)) : null;
  const isUpdate = status.installed && status.update_available;

  return (
    <div className="flex flex-col gap-1.5 rounded-md border border-border bg-muted/30 p-2 text-xs">
      <p className="text-muted-foreground">
        {isUpdate
          ? t("displays.html.engineUpdateAvailable", { version: status.expected_version })
          : t("displays.html.engineMissing")}
      </p>
      <div className="flex items-center gap-2">
        <Button
          type="button"
          size="sm"
          variant="outline"
          className="h-7 text-xs"
          disabled={downloading}
          onClick={onDownload}
        >
          {downloading ? (
            <Loader2 className="mr-1.5 size-3.5 animate-spin" />
          ) : (
            <Download className="mr-1.5 size-3.5" />
          )}
          {downloading
            ? t("displays.html.downloadingEngine")
            : isUpdate
              ? t("displays.html.updateEngine")
              : t("displays.html.downloadEngine")}
        </Button>
      </div>
      {downloading && (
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
          {percent !== null && <span className="w-9 text-right text-[11px] text-muted-foreground">{percent}%</span>}
        </div>
      )}
    </div>
  );
}
