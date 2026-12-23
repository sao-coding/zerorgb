import { Link, Outlet, createFileRoute, useMatchRoute, useRouterState } from "@tanstack/react-router";
import { Cable, Cpu, Download, Globe, Info, Radio, ShieldCheck, SlidersHorizontal, Sparkles } from "lucide-react";
import { useTranslation } from "react-i18next";
import { PageHeader } from "@/components/layout/page-header";
import { PAGE_MAX_W } from "@/lib/layout";
import { useAppStore } from "@/store/app-store";
import { cn } from "cn";

export const Route = createFileRoute("/settings")({ component: SettingsLayout });

function SettingsLayout() {
  const { t } = useTranslation();
  const pawnio = useAppStore((s) => s.platform.pawnio);
  const matchRoute = useMatchRoute();
  const pathname = useRouterState({ select: (s) => s.location.pathname });

  const groups = [
    {
      label: t("settings.groups.general"),
      items: [
        { to: "/settings" as const, label: t("settings.categories.general"), icon: SlidersHorizontal },
        { to: "/settings/startup" as const, label: t("settings.categories.startup"), icon: ShieldCheck },
        // This page is about installing PawnIO.
        ...(pawnio ? [{ to: "/settings/sensors" as const, label: t("settings.categories.sensors"), icon: Cpu }] : []),
        { to: "/settings/automation" as const, label: t("settings.categories.automation"), icon: Sparkles },
      ],
    },
    {
      label: t("settings.groups.integrations"),
      items: [
        { to: "/settings/openrgb" as const, label: t("settings.categories.openrgb"), icon: Cable },
        { to: "/settings/http-api" as const, label: t("settings.categories.httpApi"), icon: Globe },
        { to: "/settings/mqtt" as const, label: t("settings.categories.mqtt"), icon: Radio },
      ],
    },
    {
      label: t("settings.groups.system"),
      items: [
        { to: "/settings/updates" as const, label: t("settings.categories.updates"), icon: Download },
        { to: "/settings/about" as const, label: t("settings.categories.about"), icon: Info },
      ],
    },
  ];

  return (
    <>
      <PageHeader title={t("settings.title")} />
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <nav
          aria-label={t("settings.title")}
          className="flex w-52 shrink-0 flex-col gap-4 overflow-y-auto border-r border-border/60 p-3"
        >
          {groups.map((group) => (
            <div key={group.label} className="flex flex-col gap-1">
              <span className="px-2.5 pb-0.5 text-[11px] font-medium tracking-wider text-muted-foreground uppercase">
                {group.label}
              </span>
              {group.items.map((item) => {
                const Icon = item.icon;
                const active = !!matchRoute({ to: item.to, fuzzy: item.to !== "/settings" });
                return (
                  <Link
                    key={item.to}
                    to={item.to}
                    className={cn(
                      "flex items-center gap-2 rounded-md px-2.5 py-1.5 text-xs font-medium transition-colors",
                      active
                        ? "bg-muted text-foreground"
                        : "text-muted-foreground hover:bg-muted/50 hover:text-foreground",
                    )}
                  >
                    <Icon className="size-3.5 shrink-0" />
                    <span className="truncate">{item.label}</span>
                  </Link>
                );
              })}
            </div>
          ))}
        </nav>

        <div key={pathname} className="flex-1 overflow-y-auto">
          <div className={cn("mx-auto w-full p-6", PAGE_MAX_W)}>
            <Outlet />
          </div>
        </div>
      </div>
    </>
  );
}
