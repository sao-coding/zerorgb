import type { EffectDescriptor, Localized, ParamSpec, ParamValue } from "@/types/api";

/** Text for `lang` (`zh-TW`, `en-US`, ...): exact locale, then its base language, then English. */
export function localized(text: Localized | undefined, lang: string, fallback = ""): string {
  if (!text) return fallback;
  const base = lang.split(/[-_]/)[0];
  return text[lang] ?? text[base] ?? text.en ?? Object.values(text)[0] ?? fallback;
}

/** Display name of a plugin effect (its localized name), or the descriptor name. */
export function effectLabel(e: EffectDescriptor, lang: string): string {
  return e.meta ? localized(e.meta.names, lang, e.name) : e.name;
}

/** Stored value of `spec`, or its default. */
export function valueOf(spec: ParamSpec, values: Record<string, ParamValue> | undefined): ParamValue {
  const v = values?.[spec.key];
  return v === undefined ? spec.default : v;
}

/** Whether the parameter shows given the current values (its dependency is met). */
export function isVisible(
  spec: ParamSpec,
  specs: ParamSpec[],
  values: Record<string, ParamValue> | undefined,
): boolean {
  const dep = spec.depends_on;
  if (!dep) return true;
  const other = specs.find((s) => s.key === dep.key);
  const current = other ? valueOf(other, values) : values?.[dep.key];
  return JSON.stringify(current) === JSON.stringify(dep.equals);
}

export interface ParamGroup {
  /** Localized header; empty for ungrouped parameters. */
  title: string;
  specs: ParamSpec[];
}

/** Visible parameters split into sections by their group, in manifest order. */
export function groupParams(
  specs: ParamSpec[],
  values: Record<string, ParamValue> | undefined,
  lang: string,
): ParamGroup[] {
  const groups: ParamGroup[] = [];
  for (const spec of specs) {
    if (!isVisible(spec, specs, values)) continue;
    const title = spec.group ? localized(spec.group, lang) : "";
    // Merge into an earlier group with the same title so a group split across
    // the manifest (e.g. two "Image processing" runs) shows as one section.
    const existing = groups.find((g) => g.title === title);
    if (existing) existing.specs.push(spec);
    else groups.push({ title, specs: [spec] });
  }
  return groups;
}

/** Values with every parameter at its default. */
export function defaultValues(specs: ParamSpec[]): Record<string, ParamValue> {
  return Object.fromEntries(specs.map((s) => [s.key, s.default]));
}

/** True when any stored value differs from its default. */
export function isModified(specs: ParamSpec[], values: Record<string, ParamValue> | undefined): boolean {
  return specs.some((s) => JSON.stringify(valueOf(s, values)) !== JSON.stringify(s.default));
}

export interface EffectSection {
  title: string;
  effects: EffectDescriptor[];
}

/**
 * Effects grouped by their localized category, in first-seen order. Effects
 * without plugin metadata (the built-in ones) come first without a heading.
 * Grouping keeps same-named effects apart, e.g. the community "Marquee" and
 * the Skydimo V1 "Marquee".
 */
export function effectSections(effects: EffectDescriptor[], lang: string): EffectSection[] {
  const sections: EffectSection[] = [];
  for (const e of effects) {
    const title = e.meta ? localized(e.meta.categories, lang) : "";
    let section = sections.find((s) => s.title === title);
    if (!section) {
      section = { title, effects: [] };
      if (title) sections.push(section);
      else sections.unshift(section);
    }
    section.effects.push(e);
  }
  return sections;
}
