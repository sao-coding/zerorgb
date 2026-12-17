import { createFileRoute } from "@tanstack/react-router";
import { MqttDevicesSection } from "@/components/settings/mqtt-devices-section";

export const Route = createFileRoute("/settings/mqtt")({
  component: MqttSettings,
});

function MqttSettings() {
  return <MqttDevicesSection />;
}
