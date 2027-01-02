import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { useSensorProblems } from "@/hooks/use-sensors";
import { MOTHERBOARD_PLUGIN } from "@/lib/motherboard";
import { send, useAppStore } from "@/store/app-store";
import { EnableControlDialog } from "./enable-control-dialog";

/** On the fans page: how to get at the motherboard's headers while they are not listed. */
export function MotherboardNotice() {
  const { t } = useTranslation();
  const device = useAppStore((s) => s.devices.find((d) => d.info.plugin_id === MOTHERBOARD_PLUGIN));
  const problem = useSensorProblems(!device).find((p) => p.source === "mobo")?.status.state;
  const [asking, setAsking] = useState(false);

  if (!device) {
    if (problem !== "pawn_io_missing" && problem !== "not_elevated") return null;
    return (
      <p className="text-xs text-muted-foreground">
        {t(problem === "not_elevated" ? "motherboard.needsAdmin" : "motherboard.needsPawnio")}
      </p>
    );
  }
  if (device.settings.control === true) return null;
  const id = device.info.id;
  return (
    <div className="flex flex-wrap items-center justify-between gap-2">
      <p className="min-w-0 flex-1 text-xs text-muted-foreground">{t("motherboard.offHint")}</p>
      <Button size="sm" variant="outline" onClick={() => setAsking(true)}>
        {t("motherboard.enable")}
      </Button>
      <EnableControlDialog
        open={asking}
        onOpenChange={setAsking}
        onConfirm={() => void send({ cmd: "set_device_settings", device: id, values: { control: true } }, id)}
      />
    </div>
  );
}
