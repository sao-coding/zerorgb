import { useState } from "react";
import { Cpu, Download, ExternalLink } from "lucide-react";
import { useTranslation } from "react-i18next";
import { SectionCard } from "@/components/section-card";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useSensorProblems } from "@/hooks/use-sensors";
import { formatApiError, installPawnio } from "@/lib/api";
import { notify } from "@/lib/notify";

const PAWNIO_RELEASES_URL = "https://github.com/namazso/PawnIO.Setup/releases";

export function SensorsSection() {
  const { t } = useTranslation();
  const [installing, setInstalling] = useState(false);
  const problems = useSensorProblems();
  const pawnIoMissing = problems.some((p) => p.status.state === "pawn_io_missing");
  const notElevated = problems.some((p) => p.status.state === "not_elevated");

  const handleInstall = async () => {
    setInstalling(true);
    try {
      const res = await installPawnio();
      notify.success(
        res.reboot_required
          ? t("settings.adminAutostart.pawnioInstalledReboot")
          : t("settings.adminAutostart.pawnioInstalled"),
      );
    } catch (e) {
      notify.error(formatApiError(e, t));
    } finally {
      setInstalling(false);
    }
  };

  const badge = pawnIoMissing ? (
    <Badge variant="secondary">{t("settings.sensors.statusMissing")}</Badge>
  ) : notElevated ? (
    <Badge variant="secondary">{t("settings.sensors.statusNeedsAdmin")}</Badge>
  ) : (
    <Badge variant="outline" className="gap-1.5">
      <span className="size-1.5 rounded-full bg-emerald-500" />
      {t("settings.sensors.statusReady")}
    </Badge>
  );

  return (
    <SectionCard
      icon={<Cpu className="size-4" />}
      title={t("settings.sensors.title")}
      description={t("settings.sensors.description")}
      actions={badge}
    >
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div className="space-y-0.5">
          <p className="text-sm font-medium">{t("settings.sensors.pawnioLabel")}</p>
          <p className="text-xs text-muted-foreground">
            {pawnIoMissing
              ? t("settings.adminAutostart.pawnioMissingHint")
              : notElevated
                ? t("settings.sensors.needsAdminHint")
                : t("settings.sensors.pawnioReadyHint")}
          </p>
        </div>
        <div className="flex items-center gap-2">
          {pawnIoMissing && (
            <Button
              variant="outline"
              size="sm"
              disabled={installing}
              onClick={() => void handleInstall()}
            >
              <Download />{" "}
              {installing
                ? t("settings.adminAutostart.installingPawnio")
                : t("settings.adminAutostart.installPawnio")}
            </Button>
          )}
          <a
            href={PAWNIO_RELEASES_URL}
            target="_blank"
            rel="noreferrer"
            className="inline-flex h-8 items-center gap-1.5 rounded-md border border-input bg-background px-2.5 text-xs font-medium hover:bg-accent hover:text-accent-foreground"
          >
            <ExternalLink className="size-3.5" />
            {t("settings.sensors.releases")}
          </a>
        </div>
      </div>
    </SectionCard>
  );
}
