import { createFileRoute } from "@tanstack/react-router";
import { SensorsSection } from "@/components/settings/sensors-section";

export const Route = createFileRoute("/settings/sensors")({
  component: SensorsSettings,
});

function SensorsSettings() {
  return <SensorsSection />;
}
