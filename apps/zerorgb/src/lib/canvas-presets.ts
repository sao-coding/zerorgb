import presetsData from "./canvas-presets.json";
import type { CanvasLayer, CanvasLayerKind, Rgb } from "@/types/api";

export type PresetCategory = "wide" | "square" | "round";

export interface NormalizedPresetLayer {
  x: number;
  y: number;
  w: number;
  h: number;
  kind: CanvasLayerKind;
}

export interface CanvasPreset {
  id: string;
  category: PresetCategory;
  nameKey: string;
  background_color: Rgb;
  layers: NormalizedPresetLayer[];
}

export const CANVAS_PRESETS = presetsData as CanvasPreset[];

export function presetCategoryFor(width: number, height: number, shape?: "rect" | "circle"): PresetCategory {
  if (width / Math.max(1, height) >= 3) return "wide";
  if (shape === "circle") return "round";
  return "square";
}

export function instantiatePreset(
  preset: CanvasPreset,
  width: number,
  height: number,
): {
  background_color: Rgb;
  layers: CanvasLayer[];
} {
  const stamp = Date.now().toString(36);
  return {
    background_color: preset.background_color,
    layers: preset.layers.map((l, idx) => ({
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
