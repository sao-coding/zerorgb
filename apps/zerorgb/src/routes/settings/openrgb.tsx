import { createFileRoute } from "@tanstack/react-router";
import { OpenRgbServerSection } from "@/components/settings/openrgb-server-section";

export const Route = createFileRoute("/settings/openrgb")({
  component: OpenRgbSettings,
});

function OpenRgbSettings() {
  return <OpenRgbServerSection />;
}
