import { createFileRoute } from "@tanstack/react-router";
import { Sparkles } from "lucide-react";
import { useTranslation } from "react-i18next";
import { EmptyState } from "@/components/section-card";

export const Route = createFileRoute("/settings/automation")({
  component: AutomationSettings,
});

function AutomationSettings() {
  const { t } = useTranslation();
  /* Slot for AutoProfileSection and display-off rules (PR #23 / feat/auto-profile). */
  return (
    <EmptyState
      icon={<Sparkles />}
      title={t("settings.automation.emptyTitle")}
      hint={t("settings.automation.emptyHint")}
    />
  );
}
