import { useTranslation } from "react-i18next";
import { useTp } from "@/lib/i18n";
import type { ReactNode } from "react";
import { Palette, Power, Sparkles } from "lucide-react";
import { Segmented } from "@/components/ui/segmented";
import { ColorPicker, PRESET_COLORS } from "@/components/color-picker";
import { ColorField } from "@/components/color-field";
import { ValueSlider } from "@/components/value-slider";
import { useDebouncedCallback } from "@/hooks/use-debounced-callback";
import { useSyncedDraft } from "@/hooks/use-synced-draft";
import { effectGradient } from "@/lib/lighting-utils";
import { EffectParamsPanel } from "@/components/effect-params";
import { effectLabel } from "@/lib/effect-params";
import type { EffectDescriptor, LightingMode, ParamValue } from "@/types/api";
import { cn } from "cn";

type Kind = "off" | "static" | "effect";

interface Draft {
  kind: Kind;
  color: string;
  effect: string;
  speed: number;
  smoothness: number;
  brightness: number;
  colors: string[];
  /** Generic parameters of a plugin effect. */
  values: Record<string, ParamValue>;
}

const DEFAULT_PALETTE = ["#ff0040", "#0080ff", "#00ff80", "#ffcc00"];

function toDraft(mode: LightingMode | undefined, effects: EffectDescriptor[]): Draft {
  const d: Draft = {
    kind: "off",
    color: "#ffffff",
    effect: effects[0]?.id ?? "rainbow_wave",
    speed: 50,
    smoothness: 8,
    brightness: 100,
    colors: [],
    values: {},
  };
  if (mode?.mode === "static") return { ...d, kind: "static", color: mode.color };
  if (mode?.mode === "effect") {
    return {
      ...d,
      kind: "effect",
      effect: mode.effect,
      speed: mode.params?.speed ?? 50,
      smoothness: mode.params?.smoothness ?? 8,
      brightness: mode.params?.brightness ?? 100,
      colors: mode.params?.colors ?? [],
      values: mode.params?.values ?? {},
    };
  }
  return d;
}

function toMode(d: Draft, count: number): LightingMode {
  if (d.kind === "off") return { mode: "off" };
  if (d.kind === "static") return { mode: "static", color: d.color };
  const colors = Array.from({ length: count }, (_, i) => d.colors[i] ?? DEFAULT_PALETTE[i % 4]);
  return {
    mode: "effect",
    effect: d.effect,
    params: {
      speed: d.speed,
      brightness: d.brightness,
      colors: count > 0 ? colors : [],
      reverse: false,
      smoothness: d.smoothness,
      ...(Object.keys(d.values).length > 0 ? { values: d.values } : {}),
    },
  };
}

/**
 * Editor for one LightingMode. Local draft only while editing; it resyncs from `mode` (the device
 * snapshot) whenever that changes and the user is idle. Emits `onCommit` debounced (~100 ms) and
 * flushes the pending write on unmount. Without `mode` (e.g. "apply to all") nothing is synced and
 * the draft starts from `seed`.
 *
 * `hardwareEffects` are the selected zone's device-provided effects ("hw:" ids), listed in their
 * own group of the effect grid.
 */
const NO_EFFECTS: EffectDescriptor[] = [];

export function LightingEditor({
  mode,
  seed,
  effects,
  hardwareEffects = NO_EFFECTS,
  pluginId,
  onCommit,
}: {
  mode?: LightingMode;
  seed?: LightingMode;
  effects: EffectDescriptor[];
  hardwareEffects?: EffectDescriptor[];
  /** Plugin that owns `hardwareEffects` (for their translations). */
  pluginId?: string;
  onCommit: (m: LightingMode) => void;
}) {
  const { t, i18n } = useTranslation();
  const tp = useTp();
  /** Display name of an effect: plugin translation for hardware effects, app translation for built-ins. */
  const effectName = (e: EffectDescriptor) =>
    e.meta
      ? effectLabel(e, i18n.language)
      : e.id.startsWith("hw:")
        ? tp(pluginId, `effect.${e.id}.name`, e.name)
        : t(`effect.${e.id}.name`, { defaultValue: e.name });
  /** Parameter label: a plugin may rename it per effect (`effect.<id>.param.<param>`). */
  const paramLabel = (e: EffectDescriptor | undefined, param: string, fallback: string) =>
    e?.id.startsWith("hw:")
      ? tp(pluginId, `effect.${e.id}.param.${param}`, fallback)
      : e
        ? t(`effect.${e.id}.param.${param}`, { defaultValue: fallback })
        : fallback;
  const [draft, setDraft] = useSyncedDraft(toDraft(mode ?? seed, effects), { enabled: mode !== undefined });
  const allEffects = [...effects, ...hardwareEffects];
  const fx = allEffects.find((e) => e.id === draft.effect);
  const emit = useDebouncedCallback((d: Draft) => {
    const f = allEffects.find((e) => e.id === d.effect);
    onCommit(toMode(d, f?.color_count ?? 0));
  }, 100);

  const update = (patch: Partial<Draft>) => {
    const next = { ...draft, ...patch };
    setDraft(next);
    emit(next);
  };

  const paletteCount = draft.kind === "effect" ? (fx?.color_count ?? 0) : 0;
  const paletteColor = (i: number) => draft.colors[i] ?? DEFAULT_PALETTE[i % 4];

  // The built-in "static" effect is covered by the Static mode, so it is not listed again.
  const visibleEffects = effects.filter((e) => e.id !== "static");
  const effectTile = (e: EffectDescriptor) => (
    <ModeTile
      key={e.id}
      name={effectName(e)}
      swatch={<span aria-hidden className="h-3 w-6 shrink-0 rounded-[2px]" style={{ background: effectGradient(e) }} />}
      on={e.id === draft.effect}
      onClick={() => update({ effect: e.id, values: {} })}
    />
  );

  return (
    <div className="flex flex-col gap-5">
      <Segmented<Kind>
        ariaLabel={t("lighting.mode")}
        value={draft.kind}
        onChange={(kind) => update({ kind })}
        options={[
          { value: "off", label: t("lighting.off"), icon: <Power /> },
          { value: "static", label: t("lighting.static"), icon: <Palette /> },
          {
            value: "effect",
            label: t("lighting.effect"),
            icon: <Sparkles />,
            disabled: allEffects.length === 0,
            title: allEffects.length === 0 ? t("lighting.noEffects") : undefined,
          },
        ]}
      />

      {draft.kind === "off" && <p className="text-sm text-muted-foreground">{t("lighting.offHint")}</p>}

      {draft.kind === "static" && (
        <div className="flex flex-col gap-2">
          <span className="text-sm font-medium">{t("lighting.color")}</span>
          <ColorPicker value={draft.color} onChange={(c) => update({ color: c })} swatches={PRESET_COLORS} />
        </div>
      )}

      {draft.kind === "effect" && (
        <>
<<<<<<< HEAD
          <div className="flex flex-col gap-2">
            <span className="text-sm font-medium">
              {hardwareEffects.length > 0 ? t("lighting.softwareEffects") : t("lighting.effects")}
            </span>
            <div role="radiogroup" className={TILE_GRID}>
              {visibleEffects.map(effectTile)}
            </div>
          </div>
          {hardwareEffects.length > 0 && (
            <div className="flex flex-col gap-2">
              <span className="text-sm font-medium">{t("lighting.builtin")}</span>
              <div role="radiogroup" className={TILE_GRID}>
                {hardwareEffects.map(effectTile)}
              </div>
            </div>
=======
          <EffectGrid
            title={hardwareEffects.length > 0 ? t("lighting.softwareEffects") : t("lighting.effects")}
            items={effects}
            nameOf={effectName}
            selected={draft.effect}
            onSelect={(id) => update({ effect: id, values: {} })}
          />
          {hardwareEffects.length > 0 && (
            <EffectGrid
              title={t("lighting.builtin")}
              items={hardwareEffects}
              nameOf={effectName}
              selected={draft.effect}
              onSelect={(id) => update({ effect: id, values: {} })}
            />
>>>>>>> de507f5 (feat(ui): generic effect parameters, capture sources and device layout flip)
          )}

          <div className="flex flex-col gap-4 rounded-lg bg-muted/40 p-4">
            <div className="text-sm font-medium">
              {fx ? t("lighting.params", { name: effectName(fx) }) : t("lighting.paramsFallback")}
            </div>
            {fx?.meta ? (
              <EffectParamsPanel
                key={fx.id}
                specs={fx.meta.params}
                values={draft.values}
                onChange={(values) => update({ values })}
              />
            ) : (
              <>
                <div className={cn("grid gap-x-6 gap-y-4", (fx?.uses_speed ?? true) && "sm:grid-cols-2")}>
                  <ValueSlider
                    label={paramLabel(fx, "brightness", t("lighting.brightness"))}
                    value={draft.brightness}
                    onChange={(v) => update({ brightness: v })}
                  />
                  {(fx?.uses_speed ?? true) && (
                    <ValueSlider
                      label={paramLabel(fx, "speed", t("lighting.speed"))}
                      value={draft.speed}
                      onChange={(v) => update({ speed: v })}
                    />
                  )}
                  {fx?.uses_smoothness && (
                    <ValueSlider
                      label={paramLabel(fx, "smoothness", t("lighting.smoothness"))}
                      value={draft.smoothness}
                      min={1}
                      max={16}
                      unit=""
                      onChange={(v) => update({ smoothness: v })}
                    />
                  )}
                </div>
                {paletteCount > 0 && (
                  <div className="flex flex-col gap-2">
                    <span className="text-sm font-medium">{paramLabel(fx, "colors", t("lighting.palette"))}</span>
                    <div className="flex flex-wrap gap-2">
                      {Array.from({ length: paletteCount }, (_, i) => (
                        <ColorField
                          key={i}
                          label={t("lighting.colorN", { n: i + 1 })}
                          value={paletteColor(i)}
                          onChange={(c) => {
                            const colors = Array.from({ length: paletteCount }, (_c, j) => paletteColor(j));
                            colors[i] = c;
                            update({ colors });
                          }}
                        />
                      ))}
                    </div>
                  </div>
                )}
              </>
            )}
          </div>
        </>
      )}
    </div>
  );
}

/** Responsive grid of equal-size effect tiles. */
export const TILE_GRID = "grid grid-cols-[repeat(auto-fill,minmax(8rem,1fr))] gap-2";

/** One radio tile: small swatch (gradient or icon) plus a single-line name. */
export function ModeTile({
  name,
  swatch,
  on,
  disabled,
  onClick,
}: {
  name: string;
  swatch: ReactNode;
  on: boolean;
  disabled?: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={on}
      disabled={disabled}
      title={name}
      onClick={onClick}
      className={cn(
        "flex h-9 min-w-0 items-center gap-2 rounded-lg border bg-background px-2.5 text-left text-xs font-medium outline-none transition-colors hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-50 dark:bg-input/20",
        on
          ? "border-primary bg-primary/10 text-foreground dark:bg-primary/10"
          : "border-border text-text-secondary hover:text-foreground",
      )}
    >
      {swatch}
      <span className={cn("min-w-0 flex-1 truncate", on && "font-semibold")}>{name}</span>
    </button>
  );
}
