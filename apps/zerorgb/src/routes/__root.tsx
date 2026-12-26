import { Outlet, createRootRoute, useRouter, useRouterState } from "@tanstack/react-router";
import { ThemeProvider } from "next-themes";
import { Loader2, TriangleAlert } from "lucide-react";
import { TooltipProvider } from "@/components/ui/tooltip";
import { Toaster } from "@/components/ui/toast";
import { AppSidebar } from "@/components/layout/app-sidebar";
import { useTranslation } from "react-i18next";
import { useAppStore } from "@/store/app-store";
import { useEffect } from "react";
import { onAppUpdateAvailable, onStoreEvent } from "@/lib/api";
import { notify } from "@/lib/notify";

export const Route = createRootRoute({ component: RootLayout });

function RootLayout() {
  const { t } = useTranslation();
  const startupError = useAppStore((s) => s.startupError);
  const daemonDisconnected = useAppStore((s) => s.daemonDisconnected);
  const daemonStarting = useAppStore((s) => s.daemonStarting);
  const router = useRouter();
  const inSetup = useRouterState({ select: (s) => s.location.pathname === "/onboarding" });
  // Results of the background startup checks (plugin index, app version).
  useEffect(() => {
    const unlisten = [
      onStoreEvent((p) => {
        if (p.updates > 0) notify.info(t("plugins.store.toastUpdates", { count: p.updates }));
        // The setup guide lists the recommendations itself.
        else if (p.recommendations > 0 && router.state.location.pathname !== "/onboarding")
          notify.info(t("plugins.store.toastRecommended", { count: p.recommendations }));
      }),
      onAppUpdateAvailable((u) => notify.info(t("settings.appUpdate.toastAvailable", { version: u.version }))),
    ];
    return () => unlisten.forEach((u) => void u.then((f) => f()));
  }, [t, router]);
  return (
    <ThemeProvider attribute="class" defaultTheme="dark" enableSystem disableTransitionOnChange>
      <TooltipProvider>
        <div className="flex h-screen w-screen overflow-hidden bg-background text-foreground">
          {!inSetup && <AppSidebar />}
          <main className="flex min-w-0 flex-1 flex-col overflow-hidden">
            {daemonDisconnected && (
              <div
                role="status"
                className="flex shrink-0 items-center gap-2 border-b bg-muted/50 px-4 py-2 text-xs text-muted-foreground"
              >
                <Loader2 className="size-3.5 shrink-0 animate-spin" />
                <span>{t("daemon.reconnecting")}</span>
              </div>
            )}
            {!daemonDisconnected && daemonStarting && (
              <div
                role="status"
                className="flex shrink-0 items-center gap-2 border-b bg-muted/50 px-4 py-2 text-xs text-muted-foreground"
              >
                <Loader2 className="size-3.5 shrink-0 animate-spin" />
                <span>{t("daemon.starting")}</span>
              </div>
            )}
            {startupError && (
              <div
                role="alert"
                className="flex shrink-0 gap-2 border-b border-destructive bg-destructive/10 px-4 py-3 text-sm"
              >
                <TriangleAlert className="mt-0.5 size-4 shrink-0 text-destructive" />
                <div className="min-w-0">
                  <p className="font-medium">{t("startup.failed")}</p>
                  <p className="font-mono text-xs break-all text-muted-foreground">{startupError}</p>
                </div>
              </div>
            )}
            <Outlet />
          </main>
        </div>
        <Toaster />
      </TooltipProvider>
    </ThemeProvider>
  );
}
