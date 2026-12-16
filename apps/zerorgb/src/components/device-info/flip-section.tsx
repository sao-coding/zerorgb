import { useId } from "react";
import { useTranslation } from "react-i18next";
import { Switch } from "@/components/ui/switch";
import { InfoSection } from "./info-section";
import { send } from "@/store/app-store";
import type { DeviceSnapshot, ZoneFlip } from "@/types/api";

const NO_FLIP: ZoneFlip = { horizontal: false, vertical: false };

/** True when the device has a zone whose layout can be mirrored (a matrix or per-LED positions). */
export function hasMirrorableZone(device: DeviceSnapshot): boolean {
  return device.info.zones.some((z) => z.kind?.type === "matrix" || (z.positions?.length ?? 0) > 0);
}

/** Per-device "flip horizontally / vertically" for matrix and positioned zones. */
export function FlipSection({ device }: { device: DeviceSnapshot }) {
  const { t } = useTranslation();
  const flip = device.flip ?? NO_FLIP;
  const hId = useId();
  const vId = useId();
  const set = (patch: Partial<ZoneFlip>) =>
    void send({ cmd: "set_zone_flip", device: device.info.id, flip: { ...flip, ...patch } }, device.info.id);
  return (
    <InfoSection title={t("deviceDetail.flip")}>
      <div className="flex flex-col gap-3">
        <div className="flex items-center justify-between gap-2">
          <label htmlFor={hId} className="text-sm font-medium">
            {t("deviceDetail.flipHorizontal")}
          </label>
          <Switch id={hId} checked={flip.horizontal} onCheckedChange={(c) => set({ horizontal: c })} />
        </div>
        <div className="flex items-center justify-between gap-2">
          <label htmlFor={vId} className="text-sm font-medium">
            {t("deviceDetail.flipVertical")}
          </label>
          <Switch id={vId} checked={flip.vertical} onCheckedChange={(c) => set({ vertical: c })} />
        </div>
        <p className="text-xs text-muted-foreground">{t("deviceDetail.flipHint")}</p>
      </div>
    </InfoSection>
  );
}
