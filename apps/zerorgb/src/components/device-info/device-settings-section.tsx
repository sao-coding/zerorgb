import { useTranslation } from "react-i18next";
import { SettingsPanel } from "@/routes/devices/-components/settings-panel";
import { MotherboardSection } from "@/components/motherboard/motherboard-section";
import { MOTHERBOARD_PLUGIN } from "@/lib/motherboard";
import { InfoSection } from "./info-section";
import type { DeviceSnapshot } from "@/types/api";

export function DeviceSettingsSection({ device }: { device: DeviceSnapshot }) {
  const { t } = useTranslation();
  if ((device.info.settings ?? []).length === 0) return null;

  return (
    <>
      {device.info.plugin_id === MOTHERBOARD_PLUGIN && <MotherboardSection device={device} />}
      <InfoSection title={t("deviceSettings.title")}>
        <SettingsPanel key={device.info.id} device={device} embedded />
      </InfoSection>
    </>
  );
}
