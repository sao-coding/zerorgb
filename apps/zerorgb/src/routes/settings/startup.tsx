import { useState } from "react";
import { Power } from "lucide-react";
import { createFileRoute } from "@tanstack/react-router";
import { useTranslation } from "react-i18next";
import { SectionCard } from "@/components/section-card";
import { AdminAutostartSection } from "@/components/settings/admin-autostart-section";
import { Button } from "@/components/ui/button";
import { formatApiError, quitDaemon } from "@/lib/api";
import { notify } from "@/lib/notify";

export const Route = createFileRoute("/settings/startup")({
  component: StartupSettings,
});

function StartupSettings() {
  const { t } = useTranslation();
  const [quitting, setQuitting] = useState(false);

  const handleQuitDaemon = async () => {
    setQuitting(true);
    try {
      await quitDaemon();
    } catch (e) {
      notify.error(formatApiError(e, t));
      setQuitting(false);
    }
  };

  return (
    <div className="flex flex-col gap-4">
      <AdminAutostartSection />
      <SectionCard
        title={t("settings.backgroundService.title")}
        description={t("settings.backgroundService.description")}
        actions={
          <Button variant="outline" size="sm" disabled={quitting} onClick={() => void handleQuitDaemon()}>
            <Power /> {quitting ? t("settings.backgroundService.quitting") : t("settings.backgroundService.quit")}
          </Button>
        }
      />
    </div>
  );
}
