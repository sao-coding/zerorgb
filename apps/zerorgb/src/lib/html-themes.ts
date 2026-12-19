import { invoke } from "@tauri-apps/api/core";
import type { ParamValue } from "@/types/api";

export type HtmlThemeTarget = { width: number; height: number } | { aspect: string };

export interface HtmlThemeParam {
  key: string;
  type: "color" | "sensor" | "text" | "bool" | "number";
  default: ParamValue;
  label?: Record<string, string>;
  min?: number;
  max?: number;
  step?: number;
}

export interface HtmlThemeManifest {
  id: string;
  name: string;
  author?: string;
  version?: string;
  fps?: number | null;
  targets?: HtmlThemeTarget[];
  params?: HtmlThemeParam[];
}

export interface HtmlThemeSummary {
  manifest: HtmlThemeManifest;
  thumbnail_data_url?: string | null;
  has_animations: boolean;
}

export interface HtmlThemeSource {
  manifest: HtmlThemeManifest;
  html: string;
  css: string;
}

export interface HtmlDiagnostic {
  kind: "template" | "css" | "asset" | "render";
  message: string;
  line?: number | null;
  file?: string | null;
}

export interface HtmlPreviewResult {
  jpeg_data_url?: string | null;
  errors: HtmlDiagnostic[];
  render_ms?: number | null;
  animation_plan: string;
}

export interface HtmlSensorCtx {
  value: number;
  unit: string;
  label: string;
  min: number;
  max: number;
  frac: number;
}

export interface HtmlTemplateContext {
  screen: { width: number; height: number; round: boolean };
  now: {
    hour: number;
    minute: number;
    second: number;
    hour12: number;
    ampm: string;
    year: number;
    month: number;
    day: number;
    weekday: string;
    weekday_short: string;
    iso_date: string;
  };
  sensors: Record<string, HtmlSensorCtx>;
  cpu: Record<string, HtmlSensorCtx | undefined>;
  gpu: Record<string, HtmlSensorCtx | undefined>;
  ram: Record<string, HtmlSensorCtx | undefined>;
  fans: { label: string; rpm: number }[];
  net: Record<string, HtmlSensorCtx | undefined>;
  params: Record<string, ParamValue>;
}

export function themeFitsScreen(manifest: HtmlThemeManifest, width: number, height: number, round: boolean): boolean {
  const targets = manifest.targets ?? [];
  if (targets.length === 0) return true;
  return targets.some((t) => {
    if ("width" in t && "height" in t) {
      return t.width === width && t.height === height;
    }
    if ("aspect" in t) {
      if (t.aspect === "round") return round;
      if (t.aspect === "square") return !round && width === height;
      if (t.aspect === "wide") return !round && width > height * 2;
      if (t.aspect === "portrait") return !round && height > width;
    }
    return true;
  });
}

export function listHtmlThemes(): Promise<HtmlThemeSummary[]> {
  return invoke("list_html_themes");
}

export function getHtmlTheme(id: string): Promise<HtmlThemeSource> {
  return invoke("get_html_theme", { id });
}

export function saveHtmlTheme(manifest: HtmlThemeManifest, html: string, css: string): Promise<HtmlDiagnostic[]> {
  return invoke("save_html_theme", { manifest, html, css });
}

export function createHtmlTheme(id: string, name: string, exampleId?: string): Promise<HtmlThemeManifest> {
  return invoke("create_html_theme", { id, name, exampleId: exampleId ?? null });
}

export function importHtmlTheme(zipPath: string): Promise<HtmlThemeManifest> {
  return invoke("import_html_theme", { zipPath });
}

export function exportHtmlTheme(id: string, zipPath: string): Promise<void> {
  return invoke("export_html_theme", { id, zipPath });
}

export function deleteHtmlTheme(id: string): Promise<void> {
  return invoke("delete_html_theme", { id });
}

export function previewHtml(args: {
  themeId?: string;
  html?: string;
  css?: string;
  manifest?: HtmlThemeManifest;
  params?: Record<string, ParamValue>;
  width: number;
  height: number;
  round: boolean;
  timeMs?: number;
}): Promise<HtmlPreviewResult> {
  return invoke("preview_html", {
    themeId: args.themeId ?? null,
    html: args.html ?? null,
    css: args.css ?? null,
    manifest: args.manifest ?? null,
    params: args.params ?? null,
    width: args.width,
    height: args.height,
    round: args.round,
    timeMs: args.timeMs ?? 0,
  });
}

export function htmlContextSample(): Promise<HtmlTemplateContext> {
  return invoke("html_context_sample");
}
