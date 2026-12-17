import type { ReactNode } from "react";
import { createFileRoute } from "@tanstack/react-router";
import { useTheme } from "next-themes";
import { useEffect, useState } from "react";
import { FileDown, FileUp, FolderOpen, Palette } from "lucide-react";
import { useTranslation } from "react-i18next";
import { SectionCard } from "@/components/section-card";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { AdminAutostartSection } from "@/components/settings/admin-autostart-section";
import { HttpApiSection } from "@/components/settings/http-api-section";
import { MqttDevicesSection } from "@/components/settings/mqtt-devices-section";
import { OpenRgbServerSection } from "@/components/settings/openrgb-server-section";
import { SensorsSection } from "@/components/settings/sensors-section";
import { configDirPath, errorMessage, getLogDir, openConfigDir, openLogDir } from "@/lib/api";
import { setLanguage } from "@/lib/i18n";
import { notify } from "@/lib/notify";
import { profileActions } from "@/lib/profile-actions";
import { useAppStore } from "@/store/app-store";

export const Route = createFileRoute("/settings/")({
  component: GeneralSettings,
});

function SettingsGroup({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-3">
      <h2 className="px-0.5 text-xs font-medium tracking-wider text-muted-foreground uppercase">{title}</h2>
      <div className="flex flex-col gap-3">{children}</div>
    </section>
  );
}

function ConfigAndDataSection() {
  const { t } = useTranslation();
  const [configDir, setConfigDir] = useState<string | null>(null);
  const [logDir, setLogDir] = useState<string | null>(null);

  useEffect(() => {
    configDirPath()
      .then(setConfigDir)
      .catch((e: unknown) => notify.error(errorMessage(e)));
    getLogDir()
      .then(setLogDir)
      .catch((e: unknown) => notify.error(errorMessage(e)));
  }, []);

  return (
    <SectionCard title={t("settings.groups.data")} description={t("settings.configFileDescription")}>
      <div className="flex flex-col gap-4">
        <div className="flex flex-wrap items-center justify-between gap-4">
          <div className="space-y-0.5">
            <p className="text-sm font-medium">{t("settings.configFile")}</p>
            <p className="text-xs text-muted-foreground">{t("settings.configFileDescription")}</p>
          </div>
          <div className="flex items-center gap-2">
            <Button variant="outline" size="sm" onClick={() => void profileActions.importConfig()}>
              <FileDown /> {t("settings.importConfig")}
            </Button>
            <Button variant="outline" size="sm" onClick={() => void profileActions.exportConfig()}>
              <FileUp /> {t("settings.exportConfig")}
            </Button>
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-4">
          <div className="min-w-0 flex-1 space-y-0.5">
            <p className="text-sm font-medium">{t("settings.appData")}</p>
            <p className="truncate font-mono text-xs text-muted-foreground select-all" title={configDir ?? ""}>
              {configDir ?? "…"}
            </p>
          </div>
          <Button
            variant="outline"
            size="sm"
            onClick={() => void openConfigDir().catch((e: unknown) => notify.error(errorMessage(e)))}
          >
            <FolderOpen /> {t("settings.openConfigDir")}
          </Button>
        </div>

        <div className="flex flex-wrap items-center justify-between gap-4">
          <div className="min-w-0 flex-1 space-y-0.5">
            <p className="text-sm font-medium">{t("settings.logs")}</p>
            <p className="truncate font-mono text-xs text-muted-foreground select-all" title={logDir ?? ""}>
              {logDir ?? "…"}
            </p>
          </div>
          <Button
            variant="outline"
            size="sm"
            onClick={() => void openLogDir().catch((e: unknown) => notify.error(errorMessage(e)))}
          >
            <FolderOpen /> {t("settings.openLogDir")}
          </Button>
        </div>
      </div>
    </SectionCard>
  );
}

function GeneralSettings() {
  const { t } = useTranslation();
  const { theme, setTheme } = useTheme();
  const locale = useAppStore((s) => s.locale);
  const languages = useAppStore((s) => s.languages);

  return (
    <div className="flex flex-col gap-6">
      <SettingsGroup title={t("settings.groups.general")}>
        <SectionCard
          icon={<Palette className="size-4" />}
          title={t("settings.appearance")}
          description={t("settings.appearanceDescription")}
        >
          <div className="flex flex-col gap-4">
            <div className="flex flex-wrap items-center justify-between gap-4">
              <div className="space-y-0.5">
                <Label htmlFor="settings-theme">{t("settings.theme")}</Label>
                <p className="text-xs text-muted-foreground">{t("settings.appearanceDescription")}</p>
              </div>
              <Select
                items={{
                  light: t("settings.themeLight"),
                  dark: t("settings.themeDark"),
                  system: t("settings.themeSystem"),
                }}
                value={theme ?? "dark"}
                onValueChange={(v) => v && setTheme(v)}
              >
                <SelectTrigger id="settings-theme" className="w-48" aria-label={t("settings.theme")}>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="light">{t("settings.themeLight")}</SelectItem>
                  <SelectItem value="dark">{t("settings.themeDark")}</SelectItem>
                  <SelectItem value="system">{t("settings.themeSystem")}</SelectItem>
                </SelectContent>
              </Select>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-4">
              <div className="space-y-0.5">
                <Label htmlFor="settings-language">{t("settings.language")}</Label>
                <p className="text-xs text-muted-foreground">{t("settings.languageDescription")}</p>
              </div>
              <Select
                items={Object.fromEntries(languages.map((l) => [l.tag, l.name]))}
                value={locale}
                onValueChange={(v) => v && void setLanguage(v)}
              >
                <SelectTrigger id="settings-language" className="w-48" aria-label={t("settings.languageLabel")}>
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {languages.map((l) => (
                    <SelectItem key={l.tag} value={l.tag}>
                      {l.name}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          </div>
        </SectionCard>

        <AdminAutostartSection />
        {/* Slot for AutoProfileSection (PR #23 / feat/auto-profile) */}
        <ConfigAndDataSection />
      </SettingsGroup>

      <SettingsGroup title={t("settings.groups.sensors")}>
        <SensorsSection />
      </SettingsGroup>

      <SettingsGroup title={t("settings.groups.integrations")}>
        <OpenRgbServerSection />
        <HttpApiSection />
        <MqttDevicesSection />
      </SettingsGroup>
    </div>
  );
}
