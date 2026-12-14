import type { TFunction } from "i18next";
import type { StoreCompat, StoreEntry } from "@/types/api";
import { errorMessage, storeErrorKind } from "@/lib/api";

/** Pick `map[lang]`, then the base language, then English, then `fallback`. */
export function localized(map: Record<string, string> | undefined, lang: string, fallback: string): string {
  if (!map) return fallback;
  const lower = lang.toLowerCase();
  const exact = Object.keys(map).find((k) => k.toLowerCase() === lower);
  if (exact) return map[exact];
  const base = lower.split(/[-_]/)[0];
  const sameBase = Object.keys(map).find((k) => k.toLowerCase().split(/[-_]/)[0] === base);
  if (sameBase) return map[sameBase];
  return map.en ?? fallback;
}

export const entryName = (e: Pick<StoreEntry, "name" | "names">, lang: string) => localized(e.names, lang, e.name);
export const entryDescription = (e: Pick<StoreEntry, "description">, lang: string) =>
  localized(e.description, lang, "");

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KiB`;
  return `${(n / 1024 / 1024).toFixed(1)} MiB`;
}

export const hex4 = (n: number) => n.toString(16).padStart(4, "0");

/** Translated text of a store command error (kind first, English detail appended). */
export function storeErrorText(t: TFunction, e: unknown): string {
  const kind = storeErrorKind(e);
  const detail = errorMessage(e);
  const known = t(`plugins.store.errors.${kind}`, { defaultValue: "" });
  return known ? `${known} (${detail})` : detail;
}

export function compatText(t: TFunction, c: StoreCompat): string | null {
  switch (c.state) {
    case "ok":
      return null;
    case "app_too_old":
      return t("plugins.store.needsApp", { version: c.min_app_version });
    case "api_unsupported":
      return t("plugins.store.apiUnsupported", { api: c.api });
  }
}
