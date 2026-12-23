import { createFileRoute, useNavigate } from "@tanstack/react-router";
import { ArrowLeft, ArrowRight, Check } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { cn } from "cn";
import { PageHeader } from "@/components/layout/page-header";
import { DetectStep } from "@/components/onboarding/detect-step";
import { FinishStep } from "@/components/onboarding/finish-step";
import { PluginsStep } from "@/components/onboarding/plugins-step";
import { usePluginStore } from "@/components/plugins/use-plugin-store";
import { Button } from "@/components/ui/button";
import { errorMessage, getOnboarding, setOnboarding } from "@/lib/api";
import { initialStep, neighbourStep, STEPS, unclaimedDevices } from "@/lib/onboarding";
import { notify } from "@/lib/notify";
import { refreshDevices, send, useAppStore } from "@/store/app-store";
import type { Onboarding, OnboardingStep } from "@/types/api";

export const Route = createFileRoute("/onboarding")({ component: OnboardingPage });

/** A rescan only queues work in the runtime; give it time before reading the result. */
const SCAN_SETTLE_MS = 1500;

const persist = (next: Onboarding) => setOnboarding(next).catch((e: unknown) => notify.error(errorMessage(e)));

function OnboardingPage() {
  const { t } = useTranslation();
  const navigate = useNavigate();
  const devices = useAppStore((s) => s.devices);
  const store = usePluginStore({ autoLoad: false });
  const { loadIndex } = store;
  const [saved, setSaved] = useState<Onboarding | null>(null);
  const [scanning, setScanning] = useState(true);
  const started = useRef(false);

  // One pass for both steps: device names come from matching against the store index.
  const scan = useCallback(async () => {
    setScanning(true);
    await send({ cmd: "rescan" });
    await new Promise((resolve) => {
      setTimeout(resolve, SCAN_SETTLE_MS);
    });
    await Promise.all([refreshDevices(), loadIndex(true)]);
    setScanning(false);
  }, [loadIndex]);

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    void getOnboarding()
      .then((s) => setSaved({ completed: s.completed, step: initialStep(s) }))
      .catch((e: unknown) => {
        notify.error(errorMessage(e));
        setSaved({ completed: false, step: "detect" });
      });
    void scan();
  }, [scan]);

  const goTo = (step: OnboardingStep) => {
    if (!saved) return;
    const next = { ...saved, step };
    setSaved(next);
    void persist(next);
  };

  /** "Later" leaves the state as it is, so the next start resumes here. */
  const leave = () => void navigate({ to: "/" });
  const complete = () => void persist({ completed: true, step: "detect" }).then(leave);

  const step = saved?.step ?? "detect";
  const index = STEPS.indexOf(step);
  const unclaimed = unclaimedDevices(store.view);
  const busy = Object.keys(store.busy).length > 0;

  return (
    <>
      <PageHeader
        title={t("onboarding.title")}
        actions={
          <Button size="sm" variant="ghost" onClick={complete}>
            {t("onboarding.skip")}
          </Button>
        }
      />
      <div className="flex-1 overflow-y-auto">
        <div className="mx-auto flex w-full max-w-2xl flex-col gap-4 p-6">
          <ol className="flex flex-wrap items-center gap-x-4 gap-y-2 text-xs font-medium">
            {STEPS.map((s, i) => (
              <li
                key={s}
                aria-current={s === step ? "step" : undefined}
                className={cn("flex items-center gap-1.5", s !== step && "text-muted-foreground")}
              >
                <span
                  className={cn(
                    "flex size-5 items-center justify-center rounded-full border tabular-nums",
                    s === step && "border-primary bg-primary text-primary-foreground",
                  )}
                >
                  {i < index ? <Check className="size-3" /> : i + 1}
                </span>
                {t(`onboarding.steps.${s}`)}
              </li>
            ))}
          </ol>

          {saved && step === "detect" && (
            <DetectStep devices={devices} unclaimed={unclaimed} scanning={scanning} onRescan={() => void scan()} />
          )}
          {saved && step === "plugins" && (
            <PluginsStep
              store={store}
              scanning={scanning}
              hasDevices={devices.length > 0 || unclaimed.length > 0}
              onRescan={() => void scan()}
              onLater={leave}
            />
          )}
          {saved && step === "finish" && (
            <FinishStep devices={devices} scanning={scanning} onRescan={() => void scan()} onDone={complete} />
          )}

          {saved && (
            <div className="flex flex-wrap items-center justify-between gap-2">
              {index > 0 ? (
                <Button variant="ghost" disabled={busy} onClick={() => goTo(neighbourStep(step, -1))}>
                  <ArrowLeft /> {t("onboarding.back")}
                </Button>
              ) : (
                <span />
              )}
              {index < STEPS.length - 1 && (
                <Button variant="outline" disabled={busy} onClick={() => goTo(neighbourStep(step, 1))}>
                  {t("onboarding.next")} <ArrowRight />
                </Button>
              )}
            </div>
          )}
        </div>
      </div>
    </>
  );
}
