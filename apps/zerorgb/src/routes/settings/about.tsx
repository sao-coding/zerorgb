import { useEffect, useState } from "react";
import { createFileRoute } from "@tanstack/react-router";
import { getTauriVersion, getVersion } from "@tauri-apps/api/app";
import { Bug, ExternalLink, History, Star } from "lucide-react";
import { useTranslation } from "react-i18next";
import { AppUpdateSection } from "@/components/settings/app-update-section";
import { Card, CardContent } from "@/components/ui/card";

export const Route = createFileRoute("/settings/about")({ component: AboutPage });

const REPO_URL = "https://github.com/sao-coding/zerorgb";
const ISSUES_URL = "https://github.com/sao-coding/zerorgb/issues";
const RELEASES_URL = "https://github.com/sao-coding/zerorgb/releases";

function AboutPage() {
  const { t } = useTranslation();
  const [version, setVersion] = useState("—");
  const [tauri, setTauri] = useState("—");
  useEffect(() => {
    getVersion()
      .then(setVersion)
      .catch(() => {});
    getTauriVersion()
      .then(setTauri)
      .catch(() => {});
  }, []);

  const rows: [string, string][] = [
    [t("about.version"), version],
    [t("about.tauriVersion"), tauri],
    [t("about.license"), "AGPL-3.0-or-later"],
  ];

  const links = [
    { href: REPO_URL, label: t("about.github"), icon: ExternalLink },
    { href: REPO_URL, label: t("about.star"), icon: Star },
    { href: ISSUES_URL, label: t("about.reportBug"), icon: Bug },
    { href: RELEASES_URL, label: t("about.releases"), icon: History },
  ];

  return (
    <div className="flex flex-col gap-6">
      <section className="flex flex-col gap-3">
        <h2 className="px-0.5 text-xs font-medium tracking-wider text-muted-foreground uppercase">
          {t("settings.groups.about")}
        </h2>
        <Card>
          <CardContent className="flex flex-col gap-5">
            <div className="flex items-center gap-4">
              <img src="/logo.svg" alt="ZeroRGB" className="size-16 rounded-xl" />
              <div>
                <h3 className="text-xl font-semibold tracking-tight">ZeroRGB</h3>
                <p className="text-sm text-muted-foreground">{t("about.tagline")}</p>
              </div>
            </div>
            <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-sm">
              {rows.map(([k, v]) => (
                <div key={k} className="contents">
                  <dt className="text-muted-foreground">{k}</dt>
                  <dd className="font-mono">{v}</dd>
                </div>
              ))}
            </dl>
            <div className="flex flex-wrap gap-2">
              {links.map(({ href, label, icon: Icon }) => (
                <a
                  key={label}
                  href={href}
                  target="_blank"
                  rel="noreferrer"
                  className="inline-flex h-8 items-center gap-1.5 rounded-md border border-input bg-background px-2.5 text-xs font-medium hover:bg-accent hover:text-accent-foreground"
                >
                  <Icon className="size-3.5" />
                  {label}
                </a>
              ))}
            </div>
            <p className="text-xs text-muted-foreground">{t("about.notice")}</p>
          </CardContent>
        </Card>
      </section>

      <section className="flex flex-col gap-3">
        <h2 className="px-0.5 text-xs font-medium tracking-wider text-muted-foreground uppercase">
          {t("settings.groups.updates")}
        </h2>
        <AppUpdateSection />
      </section>
    </div>
  );
}
