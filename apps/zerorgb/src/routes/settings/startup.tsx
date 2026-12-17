import { createFileRoute } from "@tanstack/react-router";
import { AdminAutostartSection } from "@/components/settings/admin-autostart-section";

export const Route = createFileRoute("/settings/startup")({
  component: StartupSettings,
});

function StartupSettings() {
  return <AdminAutostartSection />;
}
