import { useState } from "react";
import {
  ColorArea,
  ColorField as AriaColorField,
  ColorSlider,
  ColorSwatch,
  ColorSwatchPicker,
  ColorSwatchPickerItem,
  ColorThumb,
  Input,
  SliderTrack,
  parseColor,
  type Color,
} from "react-aria-components";
import { Plus, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useSavedColors } from "@/hooks/use-saved-colors";
import { cn } from "cn";

/** Preset colours of the inline picker. */
export const PRESET_COLORS = [
  "#ff0000",
  "#ff8000",
  "#ffff00",
  "#00ff00",
  "#00ffff",
  "#0000ff",
  "#8000ff",
  "#ff2d95",
  "#ffffff",
];

const THUMB =
  "box-border size-4 rounded-full border-2 border-white shadow-[0_0_0_1px_rgba(0,0,0,0.5)] outline-none data-[focus-visible]:ring-2 data-[focus-visible]:ring-ring";
const SWATCH_ITEM =
  "relative size-5 cursor-pointer rounded-md outline-none ring-1 ring-foreground/20 data-[focus-visible]:ring-2 data-[focus-visible]:ring-ring data-[selected]:ring-2 data-[selected]:ring-primary data-[disabled]:pointer-events-none data-[disabled]:opacity-50";

function toHsb(hex: string): Color {
  try {
    return parseColor(hex).toFormat("hsb");
  } catch {
    return parseColor("#ffffff").toFormat("hsb");
  }
}

/** Holds an HSB colour (so the hue survives grey / black) in sync with a hex string value. */
function useHsbColor(value: string, onChange: (hex: string) => void) {
  const [color, setColor] = useState<Color>(() => toHsb(value));
  const current = color.toString("hex");
  let shown = color;
  if (current.toLowerCase() !== value.toLowerCase()) {
    shown = toHsb(value);
    setColor(shown);
  }
  const set = (c: Color | null) => {
    if (!c) return;
    const hsb = c.toFormat("hsb");
    setColor(hsb);
    onChange(hsb.toString("hex"));
  };
  return [shown, set] as const;
}

/**
 * Saturation/brightness area, hue slider, hex input and a swatch row (presets or recent colours).
 * The value contract is a `#rrggbb` string.
 */
export function ColorPicker({
  value,
  onChange,
  swatches,
  swatchesLabel,
  disabled,
  areaClassName,
  className,
}: {
  value: string;
  onChange: (hex: string) => void;
  swatches?: string[];
  swatchesLabel?: string;
  disabled?: boolean;
  areaClassName?: string;
  className?: string;
}) {
  const { t } = useTranslation();
  const [color, setColor] = useHsbColor(value, onChange);
  const saved = useSavedColors();
  const [editing, setEditing] = useState(false);
  const isSaved = saved.colors.includes(value.toLowerCase());

  return (
    <div className={cn("flex flex-col gap-3", className)}>
      <ColorArea
        aria-label={t("color.saturationBrightness")}
        colorSpace="hsb"
        xChannel="saturation"
        yChannel="brightness"
        value={color}
        onChange={setColor}
        isDisabled={disabled}
        className={cn("h-36 w-full shrink-0 rounded-md border border-border", areaClassName)}
      >
        <ColorThumb className={THUMB} />
      </ColorArea>
      <ColorSlider
        aria-label={t("lighting.hue")}
        colorSpace="hsb"
        channel="hue"
        value={color}
        onChange={setColor}
        isDisabled={disabled}
      >
        <SliderTrack className="h-3 w-full rounded-md border border-border">
          <ColorThumb className={cn(THUMB, "top-1/2")} />
        </SliderTrack>
      </ColorSlider>
      <div className="flex items-center gap-2">
        <span className="size-6 shrink-0 rounded-md ring-1 ring-foreground/20" style={{ background: value }} />
        <AriaColorField
          aria-label={t("color.hex")}
          value={color}
          onChange={(c) => c && setColor(c)}
          isDisabled={disabled}
          className="min-w-0 flex-1"
        >
          <Input className="h-7 w-full min-w-0 rounded-md border bg-background px-2 font-mono text-xs uppercase outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 disabled:opacity-50 dark:bg-input/30" />
        </AriaColorField>
      </div>
      {swatches && swatches.length > 0 && (
        <div className="flex flex-col gap-1.5">
          {swatchesLabel && <span className="text-xs text-muted-foreground">{swatchesLabel}</span>}
          <ColorSwatchPicker
            aria-label={swatchesLabel ?? t("color.presets")}
            value={color}
            onChange={setColor}
            className="flex flex-wrap gap-1.5"
          >
            {swatches.map((c) => (
              <ColorSwatchPickerItem
                key={c}
                color={c}
                aria-label={t("color.use", { value: c })}
                className={SWATCH_ITEM}
              >
                <ColorSwatch className="size-full rounded-md" />
              </ColorSwatchPickerItem>
            ))}
          </ColorSwatchPicker>
        </div>
      )}
      <div className="flex flex-col gap-1.5">
        <div className="flex items-center justify-between">
          <span className="text-xs text-muted-foreground">{t("color.saved")}</span>
          {saved.colors.length > 0 && (
            <button
              type="button"
              onClick={() => setEditing((e) => !e)}
              className="rounded px-1 text-xs text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring"
            >
              {editing ? t("color.done") : t("color.edit")}
            </button>
          )}
        </div>
        <div className="flex flex-wrap gap-1.5">
          {editing
            ? saved.colors.map((c) => (
                <button
                  key={c}
                  type="button"
                  aria-label={t("color.removeSaved", { value: c })}
                  onClick={() => {
                    saved.remove(c);
                    if (saved.colors.length <= 1) setEditing(false);
                  }}
                  className="group relative size-5 rounded-md outline-none ring-1 ring-foreground/20 focus-visible:ring-2 focus-visible:ring-ring"
                  style={{ background: c }}
                >
                  <span className="absolute inset-0 flex items-center justify-center rounded-md bg-black/45 text-white">
                    <X className="size-3" />
                  </span>
                </button>
              ))
            : saved.colors.length > 0 && (
                <ColorSwatchPicker aria-label={t("color.saved")} value={color} onChange={setColor} className="contents">
                  {saved.colors.map((c) => (
                    <ColorSwatchPickerItem
                      key={c}
                      color={c}
                      aria-label={t("color.use", { value: c })}
                      className={SWATCH_ITEM}
                    >
                      <ColorSwatch className="size-full rounded-md" />
                    </ColorSwatchPickerItem>
                  ))}
                </ColorSwatchPicker>
              )}
          {!editing && (
            <button
              type="button"
              disabled={disabled || isSaved || saved.full}
              onClick={() => saved.add(value)}
              title={saved.full ? t("color.savedFull") : isSaved ? t("color.alreadySaved") : t("color.saveCurrent")}
              aria-label={t("color.saveCurrent")}
              className="flex size-5 items-center justify-center rounded-md border border-dashed border-foreground/30 text-muted-foreground outline-none hover:border-foreground/60 hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring disabled:pointer-events-none disabled:opacity-40"
            >
              <Plus className="size-3" />
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
