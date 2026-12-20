import type { SystemSensorInfo } from "@/types/api";

export const UNIT_TEXT: Record<SystemSensorInfo["unit"], string> = {
  celsius: "℃",
  rpm: "RPM",
  percent: "%",
  watts: "W",
  mhz: "MHz",
  megabytes: "MB",
  other: "",
};
