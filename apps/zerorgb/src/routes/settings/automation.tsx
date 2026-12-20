import { createFileRoute } from "@tanstack/react-router";
import { AutoProfileSection } from "@/components/settings/auto-profile-section";

export const Route = createFileRoute("/settings/automation")({
  component: AutomationSettings,
});

function AutomationSettings() {
  return (
    <div className="flex flex-col gap-4">
      <AutoProfileSection />
    </div>
  );
}
