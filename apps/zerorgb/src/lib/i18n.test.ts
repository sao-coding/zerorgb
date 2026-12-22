import { describe, expect, it } from "vitest";
import { matchLanguage } from "@/lib/i18n";
import en from "@/locales/en.json";
import zhTW from "@/locales/zh-TW.json";
import zhCN from "@/locales/zh-CN.json";
import ja from "@/locales/ja.json";
import ru from "@/locales/ru.json";
import ko from "@/locales/ko.json";
import de from "@/locales/de.json";
import ptBR from "@/locales/pt-BR.json";
import es from "@/locales/es.json";
import fr from "@/locales/fr.json";
import pl from "@/locales/pl.json";

const BUNDLES: Record<string, Record<string, unknown>> = {
  "zh-TW": zhTW,
  "zh-CN": zhCN,
  ja,
  ru,
  ko,
  de,
  "pt-BR": ptBR,
  es,
  fr,
  pl,
};

function flatten(obj: Record<string, unknown>, prefix = ""): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(obj)) {
    const key = prefix ? `${prefix}.${k}` : k;
    if (v && typeof v === "object" && !Array.isArray(v)) {
      Object.assign(out, flatten(v as Record<string, unknown>, key));
    } else if (typeof v === "string") {
      out[key] = v;
    }
  }
  return out;
}

function placeholders(s: string): string[] {
  return [...s.matchAll(/\{\{([^}]+)\}\}/g)].map((m) => m[1].trim()).toSorted();
}

describe("App i18n locales", () => {
  const enFlat = flatten(en);
  const enKeys = Object.keys(enFlat);

  it("includes every key of en.json in every bundled locale with matching placeholders", () => {
    for (const [tag, bundle] of Object.entries(BUNDLES)) {
      const flat = flatten(bundle);
      const missing = enKeys.filter((k) => !(k in flat));
      expect(missing, `${tag} is missing keys`).toEqual([]);

      for (const k of enKeys) {
        expect(flat[k].trim().length, `${tag}:${k} is empty`).toBeGreaterThan(0);
        expect(placeholders(flat[k]), `${tag}:${k} placeholders mismatch`).toEqual(placeholders(enFlat[k]));
      }
    }
  });

  it("provides _one, _few, _many, and _other plural forms for ru and pl", () => {
    const pluralBases = enKeys.filter((k) => k.endsWith("_one")).map((k) => k.slice(0, -"_one".length));
    expect(pluralBases.length).toBeGreaterThan(0);

    for (const tag of ["ru", "pl"] as const) {
      const flat = flatten(BUNDLES[tag]);
      for (const base of pluralBases) {
        for (const suffix of ["_one", "_few", "_many", "_other"]) {
          const key = `${base}${suffix}`;
          expect(typeof flat[key], `${tag} missing plural ${key}`).toBe("string");
          expect(placeholders(flat[key]), `${tag}:${key} placeholders mismatch`).toEqual(
            placeholders(enFlat[`${base}_one`]),
          );
        }
      }
    }
  });

  it("sets native _meta.name for all bundled locales", () => {
    const expected: Record<string, string> = {
      "zh-TW": "繁體中文",
      "zh-CN": "简体中文",
      ja: "日本語",
      ru: "Русский",
      ko: "한국어",
      de: "Deutsch",
      "pt-BR": "Português (Brasil)",
      es: "Español",
      fr: "Français",
      pl: "Polski",
    };
    for (const [tag, name] of Object.entries(expected)) {
      expect((BUNDLES[tag]._meta as { name?: string } | undefined)?.name).toBe(name);
    }
  });

  it("matches browser languages including pt* -> pt-BR", () => {
    const available = ["zh-TW", "en", ...Object.keys(BUNDLES)];
    expect(matchLanguage(["pt"], available)).toBe("pt-BR");
    expect(matchLanguage(["pt-PT"], available)).toBe("pt-BR");
    expect(matchLanguage(["pt-BR"], available)).toBe("pt-BR");
    expect(matchLanguage(["zh-HK"], available)).toBe("zh-TW");
    expect(matchLanguage(["ru-RU"], available)).toBe("ru");
    expect(matchLanguage(["pl-PL"], available)).toBe("pl");
  });
});
