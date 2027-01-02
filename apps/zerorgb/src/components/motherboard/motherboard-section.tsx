import { useEffect, useState } from "react";
import { ClipboardCopy, Gauge, Square } from "lucide-react";
import { useTranslation } from "react-i18next";
import { InfoSection } from "@/components/device-info/info-section";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { fetchMotherboardFans, formatApiError } from "@/lib/api";
import { notify } from "@/lib/notify";
import { send, useAppStore } from "@/store/app-store";
import type { DeviceSnapshot, MotherboardFans } from "@/types/api";

const REPORT_URL = "https://github.com/sao-coding/zerorgb/issues/new?template=motherboard_fans.yml";

/** Measuring the motherboard's fans, and the report for boards nobody has confirmed yet. */
export function MotherboardSection({ device }: { device: DeviceSnapshot }) {
  const { t } = useTranslation();
  const id = device.info.id;
  const live = useAppStore((s) => s.telemetry[id]);
  const [report, setReport] = useState<MotherboardFans | null>(null);

  useEffect(() => {
    let dead = false;
    fetchMotherboardFans()
      .then((r) => {
        if (!dead) setReport(r);
      })
      .catch(() => {});
    return () => {
      dead = true;
    };
  }, []);

  const measuring = device.info.fans.find((f) => (live?.[f.id] ?? device.fans[f.id])?.calibrating);

  const copyReport = async () => {
    try {
      const fresh = await fetchMotherboardFans();
      setReport(fresh);
      await navigator.clipboard.writeText(fresh.text);
      notify.success(t("motherboard.reportCopied"));
    } catch (e) {
      notify.error(formatApiError(e, t));
    }
  };

  return (
    <InfoSection
      title={t("motherboard.title")}
      action={
        report && (
          <Badge variant={report.verified ? "outline" : "secondary"}>
            {t(report.verified ? "motherboard.verified" : "motherboard.unverified")}
          </Badge>
        )
      }
    >
      {report && !report.verified && (
        <p className="text-xs text-muted-foreground">
          {t("motherboard.unverifiedHint")}{" "}
          <a href={REPORT_URL} target="_blank" rel="noreferrer" className="underline underline-offset-2">
            {t("motherboard.openIssue")}
          </a>
        </p>
      )}
      {device.info.fans.length > 0 && (
        <p className="text-xs text-muted-foreground">
          {measuring ? t("motherboard.calibrating", { name: measuring.name }) : t("motherboard.calibrateHint")}
        </p>
      )}
      <div className="flex flex-wrap gap-2">
        {device.info.fans.length > 0 && (
          <Button
            size="sm"
            variant="outline"
            onClick={() => void send({ cmd: "calibrate_fans", device: id, stop: Boolean(measuring) }, id)}
          >
            {measuring ? <Square /> : <Gauge />}
            {t(measuring ? "motherboard.stop" : "motherboard.calibrate")}
          </Button>
        )}
        <Button size="sm" variant="ghost" onClick={() => void copyReport()}>
          <ClipboardCopy />
          {t("motherboard.copyReport")}
        </Button>
      </div>
    </InfoSection>
  );
}
