import { Link } from "@tanstack/react-router";
import { Lightbulb, RefreshCw, Settings, Store } from "lucide-react";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { ColorField } from "@/components/color-field";
import { SectionCard } from "@/components/section-card";
import { Button, buttonVariants } from "@/components/ui/button";
import { errorMessage, execute } from "@/lib/api";
import { lightableDevices } from "@/lib/onboarding";
import { notify } from "@/lib/notify";
import { useAppStore } from "@/store/app-store";
import type { DeviceSnapshot } from "@/types/api";

export function FinishStep({
  devices,
  scanning,
  onRescan,
  onDone,
}: {
  devices: DeviceSnapshot[];
  scanning: boolean;
  onRescan: () => void;
  onDone: () => void;
}) {
  const { t } = useTranslation();
  const pawnio = useAppStore((s) => s.platform.pawnio);
  const [color, setColor] = useState("#ffffff");
  const [applying, setApplying] = useState(false);
  const [answer, setAnswer] = useState<"ask" | "no" | null>(null);
  const lightable = lightableDevices(devices);

  const apply = async () => {
    setApplying(true);
    // Per device, so one that rejects the command does not stop the others.
    const results = await Promise.allSettled(
      lightable.map((d) =>
        execute({
          cmd: "set_lighting",
          target: { type: "device", device: d.info.id },
          mode: { mode: "static", color },
        }),
      ),
    );
    const failed = results.find((r) => r.status === "rejected");
    if (failed) notify.error(errorMessage(failed.reason));
    setApplying(false);
    setAnswer(results.some((r) => r.status === "fulfilled") ? "ask" : "no");
  };

  return (
    <>
      <SectionCard title={t("onboarding.finish.title")} description={t("onboarding.finish.hint")}>
        <div className="flex flex-wrap items-center gap-3">
          <ColorField value={color} onChange={setColor} label={t("onboarding.finish.color")} size="lg" />
          <Button disabled={applying || scanning || lightable.length === 0} onClick={() => void apply()}>
            <Lightbulb /> {t("onboarding.finish.apply")}
          </Button>
          <span className="text-xs text-muted-foreground">
            {lightable.length === 0
              ? t("onboarding.finish.noLights")
              : t("overview.deviceCount", { count: lightable.length })}
          </span>
        </div>
        {answer === "ask" && (
          <div role="status" className="flex flex-wrap items-center gap-2 border-t border-border/60 pt-4">
            <p className="mr-auto text-sm font-medium">{t("onboarding.finish.question")}</p>
            <Button size="sm" onClick={onDone}>
              {t("onboarding.finish.yes")}
            </Button>
            <Button size="sm" variant="outline" onClick={() => setAnswer("no")}>
              {t("onboarding.finish.no")}
            </Button>
          </div>
        )}
      </SectionCard>
      {(answer === "no" || (!scanning && lightable.length === 0)) && (
        <SectionCard title={t("onboarding.tips.title")}>
          <ul className="flex list-disc flex-col gap-1 pl-4 text-sm">
            <li>{t("onboarding.vendorTip")}</li>
            {pawnio && <li>{t("onboarding.tips.pawnio")}</li>}
            <li>{t("onboarding.tips.store")}</li>
          </ul>
          <div className="flex flex-wrap gap-2">
            <Button size="sm" variant="outline" disabled={scanning} onClick={onRescan}>
              <RefreshCw className={scanning ? "animate-spin" : undefined} /> {t("onboarding.rescan")}
            </Button>
            {pawnio && (
              <Link to="/settings/sensors" className={buttonVariants({ variant: "outline", size: "sm" })}>
                <Settings /> {t("onboarding.tips.openSettings")}
              </Link>
            )}
            <Link
              to="/plugins"
              search={{ tab: "store" }}
              className={buttonVariants({ variant: "outline", size: "sm" })}
            >
              <Store /> {t("onboarding.openStore")}
            </Link>
          </div>
        </SectionCard>
      )}
    </>
  );
}
