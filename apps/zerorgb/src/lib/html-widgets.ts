import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { ParamValue } from "@/types/api";

export interface HtmlWidgetParam {
  key: string;
  type: "color" | "sensor" | "text" | "bool" | "number";
  default: ParamValue;
  label?: Record<string, string>;
  min?: number;
  max?: number;
  step?: number;
}

export interface HtmlWidgetManifest {
  id: string;
  name: string;
  author?: string;
  version?: string;
  fps?: number | null;
  license?: string;
  default_size?: { w: number; h: number };
  min_size?: { w: number; h: number } | null;
  aspect?: number | null;
  tags?: string[];
  min_app_version?: string | null;
  params?: HtmlWidgetParam[];
}

export interface HtmlWidgetSummary {
  manifest: HtmlWidgetManifest;
  built_in: boolean;
  installed: boolean;
  source?: "bundled" | "store" | "local";
  thumbnail_data_url?: string | null;
  has_animations: boolean;
}

export interface HtmlWidgetSource {
  manifest: HtmlWidgetManifest;
  built_in: boolean;
  installed: boolean;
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
  engine_missing?: boolean;
}

export interface HtmlEngineStatus {
  installed: boolean;
  version?: string | null;
  expected_version: string;
  update_available: boolean;
  path?: string | null;
  running: boolean;
  last_ipc_latency_ms?: number | null;
}

export interface HtmlEngineProgress {
  downloaded: number;
  total?: number | null;
}

export const HTML_ENGINE_EVENT = "zerorgb://html-engine";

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

function daemonCall<T>(method: string, params: Record<string, unknown> = {}): Promise<T> {
  return invoke("daemon_call", { method, params });
}

export function listHtmlWidgets(): Promise<HtmlWidgetSummary[]> {
  return daemonCall("list_html_widgets");
}

export function getHtmlWidget(id: string): Promise<HtmlWidgetSource> {
  return daemonCall("get_html_widget", { id });
}

export function saveHtmlWidget(manifest: HtmlWidgetManifest, html: string, css: string): Promise<HtmlDiagnostic[]> {
  return daemonCall("save_html_widget", { manifest, html, css });
}

export function createHtmlWidget(id: string, name: string, exampleId?: string): Promise<HtmlWidgetManifest> {
  return daemonCall("create_html_widget", { id, name, example_id: exampleId ?? null });
}

export function importHtmlWidget(zipPath: string): Promise<HtmlWidgetManifest> {
  return daemonCall("import_html_widget", { zip_path: zipPath });
}

export function exportHtmlWidget(id: string, zipPath: string): Promise<void> {
  return daemonCall("export_html_widget", { id, zip_path: zipPath });
}

export function deleteHtmlWidget(id: string): Promise<void> {
  return daemonCall("delete_html_widget", { id });
}

export function previewHtml(args: {
  widgetId?: string;
  html?: string;
  css?: string;
  manifest?: HtmlWidgetManifest;
  params?: Record<string, ParamValue>;
  width: number;
  height: number;
  round: boolean;
  timeMs?: number;
}): Promise<HtmlPreviewResult> {
  return daemonCall("preview_html", {
    widget_id: args.widgetId ?? null,
    html: args.html ?? null,
    css: args.css ?? null,
    manifest: args.manifest ?? null,
    params: args.params ?? null,
    width: args.width,
    height: args.height,
    round: args.round,
    time_ms: args.timeMs ?? 0,
  });
}

export function htmlContextSample(): Promise<HtmlTemplateContext> {
  return daemonCall("html_context_sample");
}

export function htmlEngineStatus(): Promise<HtmlEngineStatus> {
  return daemonCall("html_engine_status");
}

export function htmlEngineDownload(): Promise<HtmlEngineStatus> {
  return daemonCall("html_engine_download");
}

export function onHtmlEngineProgress(cb: (p: HtmlEngineProgress) => void): Promise<UnlistenFn> {
  return listen<HtmlEngineProgress>(HTML_ENGINE_EVENT, (e) => cb(e.payload));
}
