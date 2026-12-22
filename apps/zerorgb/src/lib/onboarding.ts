//! Pure logic of the first-run guide (route `/onboarding`).
import type { DeviceSnapshot, OnboardingStep, OnboardingView, StoreEntry, StoreIndexView } from "@/types/api";

export const STEPS: readonly OnboardingStep[] = ["detect", "plugins", "finish"];

/** Open the guide on its own only while unfinished and never after a `--minimized` start. */
export const shouldAutoShow = (s: OnboardingView) => !s.completed && !s.minimized;

/** An unfinished guide resumes where it was closed; running it again starts over. */
export const initialStep = (s: Pick<OnboardingView, "completed" | "step">): OnboardingStep =>
  s.completed ? "detect" : s.step;

export function neighbourStep(step: OnboardingStep, delta: 1 | -1): OnboardingStep {
  const i = Math.min(Math.max(STEPS.indexOf(step) + delta, 0), STEPS.length - 1);
  return STEPS[i];
}

export const isWorking = (e: StoreEntry) => e.installed_version !== null && !e.broken;

/**
 * Ids listed in the plugin step: everything recommended so far. Installed plugins stay in the list
 * (with their result) although they are no longer recommended.
 */
export function mergePlan(previous: string[], view: StoreIndexView): string[] {
  const known = new Set(view.entries.map((e) => e.id));
  const ids = new Set([...previous, ...view.recommendations.map((r) => r.entry.id)]);
  return [...ids].filter((id) => known.has(id));
}

/** Listed plugins the "install all" button would install. */
export const installTargets = (entries: StoreEntry[], unchecked: ReadonlySet<string>) =>
  entries.filter((e) => !unchecked.has(e.id) && !isWorking(e) && e.compat.state === "ok");

/** Plugged-in devices no working plugin drives yet, named by the store index. */
export function unclaimedDevices(view: StoreIndexView | null): { key: string; name: string }[] {
  const found = new Map<string, string>();
  for (const e of view?.entries ?? []) {
    if (isWorking(e)) continue;
    for (const d of e.matched_devices) found.set(`${d.vid}:${d.pid}:${d.name}`, d.name);
  }
  return [...found].map(([key, name]) => ({ key, name }));
}

export const lightableDevices = (devices: DeviceSnapshot[]) => devices.filter((d) => d.info.zones.length > 0);
