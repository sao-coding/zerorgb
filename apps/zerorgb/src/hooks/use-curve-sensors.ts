import { useMemo } from "react";
import { useSensors } from "@/hooks/use-sensors";
import { useTp } from "@/lib/i18n";
import type { DeviceSnapshot } from "@/types/api";

export interface CurveSensor {
  /** Key for `FanCurve.sensor`. */
  key: string;
  label: string;
  group: "device" | "system";
}

/**
 * Temperatures a fan curve for these devices can follow: the system's, and the device's own when
 * there is only one (the runtime gives a device no readings of another one).
 */
export function useCurveSensors(devices: DeviceSnapshot[]): CurveSensor[] {
  const tp = useTp();
  const system = useSensors();
  return useMemo(() => {
    const own = devices.length === 1 ? devices[0].info : undefined;
    return [
      ...(own?.sensors ?? [])
        .filter((s) => s.unit === "celsius")
        .map((s): CurveSensor => ({
          key: `device:${own?.id}:${s.id}`,
          label: tp(own?.plugin_id, `sensor.${s.id}`, s.name),
          group: "device",
        })),
      ...system
        .filter((s) => s.unit === "celsius")
        .map((s): CurveSensor => ({ key: s.key, label: s.label, group: "system" })),
    ];
  }, [devices, system, tp]);
}
