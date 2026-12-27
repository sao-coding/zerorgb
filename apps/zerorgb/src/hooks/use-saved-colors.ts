import { useEffect, useSyncExternalStore } from "react";
import { getAppSettings, updateAppSettings, type AppSettings } from "@/lib/api";

export const SAVED_COLORS_MAX = 16;
export const RECENT_COLORS_MAX = 8;

const LEGACY_SAVED_KEY = "zerorgb.saved-colors";
const LEGACY_RECENT_KEY = "zerorgb.recent-colors";
const HEX = /^#[0-9a-f]{6}$/i;

const listeners = new Set<() => void>();
let settings: AppSettings = { version: 1, saved_colors: [], recent_colors: [] };
let loaded: Promise<void> | undefined;
let queue: Promise<unknown> = Promise.resolve();

function emit() {
  for (const l of listeners) l();
}

function sanitize(raw: unknown, max: number): string[] {
  return Array.isArray(raw) ? raw.filter((c): c is string => typeof c === "string" && HEX.test(c)).slice(0, max) : [];
}

function legacy(key: string, max: number): string[] {
  try {
    return sanitize(JSON.parse(localStorage.getItem(key) ?? "[]"), max);
  } catch {
    return [];
  }
}

function persist() {
  const snapshot = settings;
  queue = queue
    .then(() => updateAppSettings(snapshot))
    .catch((e: unknown) => console.error("failed to save app settings", e));
}

function load(): Promise<void> {
  loaded ??= getAppSettings()
    .then((s) => {
      settings = {
        ...s,
        saved_colors: sanitize(s.saved_colors, SAVED_COLORS_MAX),
        recent_colors: sanitize(s.recent_colors, RECENT_COLORS_MAX),
      };
      // One-time migration from localStorage into the settings file.
      if (settings.saved_colors.length === 0 && settings.recent_colors.length === 0) {
        const saved = legacy(LEGACY_SAVED_KEY, SAVED_COLORS_MAX);
        const recent = legacy(LEGACY_RECENT_KEY, RECENT_COLORS_MAX);
        if (saved.length > 0 || recent.length > 0) {
          settings = { ...settings, saved_colors: saved, recent_colors: recent };
          persist();
          void queue.then(() => {
            try {
              localStorage.removeItem(LEGACY_SAVED_KEY);
              localStorage.removeItem(LEGACY_RECENT_KEY);
            } catch {
              /* storage unavailable */
            }
          });
        }
      }
      emit();
    })
    .catch((e: unknown) => {
      console.error("failed to load app settings", e);
      loaded = undefined;
    });
  return loaded;
}

/** Invalidate the cached settings and refetch from the daemon. */
export function refreshSavedColors(): Promise<void> {
  loaded = undefined;
  return load();
}

function subscribe(l: () => void) {
  listeners.add(l);
  return () => listeners.delete(l);
}

function useSettings(): AppSettings {
  useEffect(() => {
    void load();
  }, []);
  return useSyncExternalStore(subscribe, () => settings);
}

async function update(patch: Partial<AppSettings>) {
  await load();
  settings = { ...settings, ...patch };
  emit();
  persist();
}

function pushRecent(hex: string) {
  const c = hex.toLowerCase();
  if (!HEX.test(c)) return;
  void update({
    recent_colors: [c, ...settings.recent_colors.filter((x) => x !== c)].slice(0, RECENT_COLORS_MAX),
  });
}

function removeSaved(hex: string) {
  void update({ saved_colors: settings.saved_colors.filter((c) => c !== hex.toLowerCase()) });
}

/** Recently used colours (newest first), stored in the app settings file. */
export function useRecentColors() {
  const { recent_colors: recent } = useSettings();
  return { recent, push: pushRecent };
}

/** User-saved colours, shared by every colour picker and persisted in the app settings file. */
export function useSavedColors() {
  const { saved_colors: colors } = useSettings();
  const add = (hex: string) => {
    const c = hex.toLowerCase();
    const cur = settings.saved_colors;
    if (!HEX.test(c) || cur.includes(c) || cur.length >= SAVED_COLORS_MAX) return;
    void update({ saved_colors: [...cur, c] });
  };
  return { colors, add, remove: removeSaved, full: colors.length >= SAVED_COLORS_MAX };
}
