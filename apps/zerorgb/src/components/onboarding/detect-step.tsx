import { Loader2, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { EmptyState, SectionCard } from "@/components/section-card";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { useTp } from "@/lib/i18n";
import type { DeviceSnapshot } from "@/types/api";
import { deviceName } from "@/utils/device";

export function DetectStep({
  devices,
  unclaimed,
  scanning,
  onRescan,
}: {
  devices: DeviceSnapshot[];
  unclaimed: { key: string; name: string }[];
  scanning: boolean;
  onRescan: () => void;
}) {
  const { t } = useTranslation();
  const tp = useTp();
  const rows = [
    ...devices.map((d) => ({ key: d.info.id, name: deviceName(tp, d.info), ready: true })),
    ...unclaimed.map((d) => ({ ...d, ready: false })),
  ];
  return (
    <SectionCard
      title={t("onboarding.detect.title")}
      description={t("onboarding.detect.hint")}
      actions={
        <Button size="sm" variant="outline" disabled={scanning} onClick={onRescan}>
          <RefreshCw className={scanning ? "animate-spin" : undefined} /> {t("onboarding.rescan")}
        </Button>
      }
    >
      {scanning ? (
        <p role="status" className="flex items-center gap-2 text-sm text-muted-foreground">
          <Loader2 className="size-4 animate-spin" /> {t("onboarding.detect.scanning")}
        </p>
      ) : rows.length === 0 ? (
        <EmptyState title={t("onboarding.noDevices")} hint={t("onboarding.vendorTip")} />
      ) : (
        <ul className="flex flex-col divide-y divide-border/60">
          {rows.map((r) => (
            <li key={r.key} className="flex items-center justify-between gap-3 py-2 text-sm first:pt-0 last:pb-0">
              <span className="min-w-0 break-words">{r.name}</span>
              <Badge variant={r.ready ? "secondary" : "outline"} className="shrink-0">
                {t(r.ready ? "onboarding.detect.ready" : "onboarding.detect.needsPlugin")}
              </Badge>
            </li>
          ))}
        </ul>
      )}
    </SectionCard>
  );
}
