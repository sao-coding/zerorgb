import { createFileRoute } from "@tanstack/react-router";
import { AppUpdateSection } from "@/components/settings/app-update-section";

export const Route = createFileRoute("/settings/updates")({
  component: UpdatesSettings,
});

function UpdatesSettings() {
  return <AppUpdateSection />;
}
