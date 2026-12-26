import { invoke } from "@tauri-apps/api/core";
import { CANVAS_PRESETS, type NormalizedPresetLayer } from "@/lib/canvas-presets";
import type { CanvasLayer, Rgb } from "@/types/api";

export type DesignTarget = { width: number; height: number } | { aspect: string };

/** A starting point for a design: built-in preset, a gauge/panel layout or an example design. */
export interface DesignTemplate {
  id: string;
  /** Translation key (presets) or literal name (example designs). */
  nameKey?: string;
  name?: string;
  targets: DesignTarget[];
  background_color: Rgb;
  layers: NormalizedPresetLayer[];
}

interface RawDesign {
  id: string;
  name: string;
  targets?: DesignTarget[];
  background_color: Rgb;
  widgets: NormalizedPresetLayer[];
}

export function templateFits(targets: DesignTarget[], width: number, height: number, round: boolean): boolean {
  if (targets.length === 0) return true;
  return targets.some((t) => {
    if ("width" in t) return t.width === width && t.height === height;
    if (t.aspect === "round") return round;
    if (t.aspect === "square") return !round && width === height;
    if (t.aspect === "wide") return !round && width > height * 2;
    if (t.aspect === "portrait") return !round && height > width;
    return false;
  });
}

const PRESET_TARGETS = {
  wide: [{ aspect: "wide" }],
  square: [{ aspect: "square" }, { aspect: "portrait" }],
  round: [{ aspect: "round" }],
} as const;

export function presetTemplates(): DesignTemplate[] {
  return CANVAS_PRESETS.map((p) => ({
    id: `preset:${p.id}`,
    nameKey: p.nameKey,
    targets: [...PRESET_TARGETS[p.category]],
    background_color: p.background_color,
    layers: p.layers,
  }));
}

/** Presets plus the example designs shipped with the app. */
export async function listDesignTemplates(): Promise<DesignTemplate[]> {
  const raw = await invoke<RawDesign[]>("daemon_call", {
    method: "list_design_templates",
    params: {},
  }).catch(() => [] as RawDesign[]);
  const designs = raw.map<DesignTemplate>((d) => ({
    id: `design:${d.id}`,
    name: d.name,
    nameKey: `displays.canvas.designNames.${d.id}`,
    targets: d.targets ?? [],
    background_color: d.background_color,
    layers: d.widgets,
  }));
  return [...designs, ...presetTemplates()];
}

export function instantiateTemplate(
  tpl: DesignTemplate,
  width: number,
  height: number,
): { background_color: Rgb; layers: CanvasLayer[] } {
  const stamp = Date.now().toString(36);
  return {
    background_color: tpl.background_color,
    layers: tpl.layers.map((l, idx) => ({
      id: `p_${stamp}_${idx}`,
      kind: structuredClone(l.kind),
      x: Math.round(l.x * width),
      y: Math.round(l.y * height),
      w: Math.max(12, Math.round(l.w * width)),
      h: Math.max(12, Math.round(l.h * height)),
      rotation: 0,
      opacity: 1,
      visible: true,
    })),
  };
}
