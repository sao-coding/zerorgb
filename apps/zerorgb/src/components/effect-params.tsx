import { useEffect, useId, useState } from "react";
import { Crop, Plus, RotateCcw, X } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { ColorField } from "@/components/color-field";
import { ValueSlider } from "@/components/value-slider";
import { fetchSources, pickRegion } from "@/lib/api";
import { presetRect, REGION_PRESETS, type RegionPreset } from "@/lib/region";
import { defaultValues, groupParams, isModified, localized, valueOf } from "@/lib/effect-params";
import type { ParamSpec, ParamValue, SourceList } from "@/types/api";

type Values = Record<string, ParamValue>;

const NO_SOURCES: SourceList = { displays: [], audio_devices: [] };
/** Locale key (`lighting.rect.preset.*`) of each capture-region preset. */
const PRESET_KEYS: Record<RegionPreset, string> = {
  full: "full",
  "21:9": "cinema",
  "2.39:1": "scope",
  "16:9": "wide",
  "4:3": "standard",
  "16:9-21:9": "film",
  custom: "custom",
};
/** Select value standing for "no explicit device" (the primary monitor / default output). */
const AUTO = "__auto__";

/** Step of a slider: the manifest's, else 0.1 for short ranges and 1 for long ones. */
function stepOf(s: ParamSpec): number {
  if (s.step && s.step > 0) return s.step;
  return (s.max ?? 100) - (s.min ?? 0) <= 10 ? 0.1 : 1;
}

function roundTo(n: number, step: number): number {
  const decimals = Math.max(0, Math.ceil(-Math.log10(step)) + 1);
  return Number(n.toFixed(decimals));
}

/**
 * Renders the generic parameters of a plugin effect: section headers, sliders, toggles, selects,
 * colours and colour lists, with dependency show/hide and a "restore defaults" button.
 */
export function EffectParamsPanel({
  specs,
  values,
  onChange,
}: {
  specs: ParamSpec[];
  values: Values | undefined;
  onChange: (values: Values) => void;
}) {
  const { t, i18n } = useTranslation();
  const lang = i18n.language;
  const needsSources = specs.some((s) => s.kind === "display" || s.kind === "audio_source" || s.kind === "rect");
  const [sources, setSources] = useState<SourceList>(NO_SOURCES);
  useEffect(() => {
    if (!needsSources) return;
    let live = true;
    void fetchSources().then((s) => {
      if (live) setSources(s);
    });
    return () => {
      live = false;
    };
  }, [needsSources]);

  const set = (key: string, value: ParamValue) => onChange({ ...values, [key]: value });
  const groups = groupParams(specs, values, lang);
  const displaySpec = specs.find((s) => s.kind === "display");
  const chosenDisplay = displaySpec ? valueOf(displaySpec, values) : null;
  const displayId = typeof chosenDisplay === "string" ? chosenDisplay : null;

  return (
    <div className="flex flex-col gap-4">
      {isModified(specs, values) && (
        <div className="flex justify-end">
          <Button variant="ghost" size="sm" className="h-7 px-2 text-xs" onClick={() => onChange(defaultValues(specs))}>
            <RotateCcw className="size-3.5" />
            {t("lighting.restoreDefaults")}
          </Button>
        </div>
      )}
      {groups.map((g, gi) => (
        <section key={`${gi}:${g.title}`} className="flex flex-col gap-3">
          {g.title && (
            <h4 className="border-b border-border-subtle pb-1 text-xs font-semibold tracking-wide text-muted-foreground uppercase">
              {g.title}
            </h4>
          )}
          <div className="grid gap-x-6 gap-y-4 sm:grid-cols-2">
            {g.specs.map((s) => (
              <ParamControl
                key={s.key}
                spec={s}
                label={localized(s.label, lang, s.key)}
                lang={lang}
                value={valueOf(s, values)}
                sources={sources}
                displayId={displayId}
                onChange={(v) => set(s.key, v)}
              />
            ))}
          </div>
        </section>
      ))}
    </div>
  );
}

function ParamControl({
  spec,
  label,
  lang,
  value,
  sources,
  displayId,
  onChange,
}: {
  spec: ParamSpec;
  label: string;
  lang: string;
  value: ParamValue;
  sources: SourceList;
  /** Monitor chosen by the `display` parameter (null = primary). */
  displayId: string | null;
  onChange: (v: ParamValue) => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  switch (spec.kind) {
    case "slider": {
      const step = stepOf(spec);
      return (
        <ValueSlider
          label={label}
          value={typeof value === "number" ? value : Number(spec.default)}
          min={spec.min ?? 0}
          max={spec.max ?? 100}
          step={step}
          unit=""
          onChange={(v) => onChange(roundTo(v, step))}
        />
      );
    }
    case "range": {
      const pair = Array.isArray(value) && value.length === 2 ? (value as number[]) : (spec.default as number[]);
      const min = spec.min ?? 0;
      const max = spec.max ?? 100;
      const step = stepOf(spec);
      return (
        <div className="flex flex-col gap-3 sm:col-span-2">
          <ValueSlider
            label={`${label} (${t("lighting.rangeMin")})`}
            value={pair[0]}
            min={min}
            max={max}
            step={step}
            unit=""
            onChange={(v) => onChange([Math.min(v, pair[1]), pair[1]])}
          />
          <ValueSlider
            label={`${label} (${t("lighting.rangeMax")})`}
            value={pair[1]}
            min={min}
            max={max}
            step={step}
            unit=""
            onChange={(v) => onChange([pair[0], Math.max(v, pair[0])])}
          />
        </div>
      );
    }
    case "toggle":
      return (
        <div className="flex items-center justify-between gap-2">
          <label htmlFor={id} className="text-sm font-medium">
            {label}
          </label>
          <Switch id={id} checked={value === true} onCheckedChange={(c) => onChange(c)} />
        </div>
      );
    case "select": {
      const options = spec.options ?? [];
      const items = Object.fromEntries(
        options.map((o) => [JSON.stringify(o.value), localized(o.label, lang, JSON.stringify(o.value))]),
      );
      return (
        <ChoiceField
          id={id}
          label={label}
          items={items}
          value={JSON.stringify(value)}
          onChange={(k) => {
            const opt = options.find((o) => JSON.stringify(o.value) === k);
            if (opt) onChange(opt.value);
          }}
        />
      );
    }
    case "color":
      return (
        <div className="flex items-center justify-between gap-2">
          <span className="text-sm font-medium">{label}</span>
          <ColorField label={label} value={typeof value === "string" ? value : "#ffffff"} onChange={onChange} />
        </div>
      );
    case "colors":
      return <ColorList spec={spec} label={label} value={value} onChange={onChange} />;
    case "display": {
      const items: Record<string, string> = {
        [AUTO]: t("lighting.sourcePrimary"),
      };
      for (const d of sources.displays) items[d.id] = d.name;
      return (
        <ChoiceField
          id={id}
          label={label}
          items={items}
          value={typeof value === "string" ? value : AUTO}
          onChange={(k) => onChange(k === AUTO ? null : k)}
        />
      );
    }
    case "audio_source": {
      const items: Record<string, string> = {
        [AUTO]: t("lighting.sourceDefaultOutput"),
      };
      for (const d of sources.audio_devices) items[d.id] = d.name;
      return (
        <ChoiceField
          id={id}
          label={label}
          items={items}
          value={typeof value === "string" ? value : AUTO}
          onChange={(k) => onChange(k === AUTO ? null : k)}
        />
      );
    }
    case "rect": {
      const target = sources.displays.find((d) => d.id === displayId) ?? sources.displays.find((d) => d.primary);
      const rect = (typeof value === "object" && value !== null && !Array.isArray(value) ? value : {}) as Record<
        string,
        ParamValue
      >;
      const num = (k: string) => (typeof rect[k] === "number" ? rect[k] : 0);
      const preset: RegionPreset =
        typeof rect.preset === "string" && (REGION_PRESETS as string[]).includes(rect.preset)
          ? (rect.preset as RegionPreset)
          : num("w") > 0
            ? "custom"
            : "full";
      // A preset shows the pixels it resolves to on the chosen monitor (the capture resolves it too).
      const resolved = target ? presetRect(preset, target.width, target.height) : null;
      const shown: Record<string, number> = resolved
        ? { x: resolved[0], y: resolved[1], w: resolved[2], h: resolved[3] }
        : preset === "full"
          ? { x: 0, y: 0, w: target?.width ?? 0, h: target?.height ?? 0 }
          : { x: num("x"), y: num("y"), w: num("w"), h: num("h") };
      const presetItems = Object.fromEntries(
        REGION_PRESETS.map((p) => [p, t(`lighting.rect.preset.${PRESET_KEYS[p]}`)]),
      );
      return (
        <div className="flex flex-col gap-2 sm:col-span-2">
          <ChoiceField
            id={`${id}-preset`}
            label={label}
            items={presetItems}
            value={preset}
            onChange={(p) => {
              const next = p as RegionPreset;
              const r = target ? presetRect(next, target.width, target.height) : null;
              if (next === "custom") onChange({ preset: next, x: shown.x, y: shown.y, w: shown.w, h: shown.h });
              else if (r) onChange({ preset: next, x: r[0], y: r[1], w: r[2], h: r[3] });
              else onChange({ preset: next, x: 0, y: 0, w: 0, h: 0 });
            }}
          />
          <div className="flex items-center justify-end gap-2">
            <Button
              variant="outline"
              size="sm"
              className="h-7 px-2 text-xs"
              disabled={target === undefined}
              onClick={() => {
                if (!target) return;
                void pickRegion(target).then((r) => {
                  if (r) onChange({ preset: "custom", x: r[0], y: r[1], w: r[2], h: r[3] });
                });
              }}
            >
              <Crop className="size-3.5" />
              {t("lighting.rect.select")}
            </Button>
          </div>
          <div className="grid grid-cols-4 gap-2">
            {(["x", "y", "w", "h"] as const).map((k) => (
              <label key={k} className="flex flex-col gap-1 text-xs text-muted-foreground">
                {t(`lighting.rect.${k}`)}
                <Input
                  type="number"
                  min={0}
                  inputMode="numeric"
                  value={shown[k]}
                  onChange={(e) => {
                    const n = Math.max(0, Math.round(Number(e.target.value) || 0));
                    onChange({ ...shown, preset: "custom", [k]: n });
                  }}
                />
              </label>
            ))}
          </div>
        </div>
      );
    }
  }
}

function ChoiceField({
  id,
  label,
  items,
  value,
  onChange,
}: {
  id: string;
  label: string;
  items: Record<string, string>;
  value: string;
  onChange: (key: string) => void;
}) {
  return (
    <div className="flex flex-col gap-2">
      <label htmlFor={id} className="text-sm font-medium">
        {label}
      </label>
      <Select items={items} value={value} onValueChange={(v) => v !== null && onChange(v)}>
        <SelectTrigger id={id} className="w-full">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          {Object.entries(items).map(([k, text]) => (
            <SelectItem key={k} value={k}>
              {text}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </div>
  );
}

function ColorList({
  spec,
  label,
  value,
  onChange,
}: {
  spec: ParamSpec;
  label: string;
  value: ParamValue;
  onChange: (v: ParamValue) => void;
}) {
  const { t } = useTranslation();
  const colors = (Array.isArray(value) ? value : []).filter((c): c is string => typeof c === "string");
  const min = spec.min_count ?? 1;
  const max = spec.max_count ?? 16;
  const fixed = min === max;
  return (
    <div className="flex flex-col gap-2 sm:col-span-2">
      <span className="text-sm font-medium">{label}</span>
      <div className="flex flex-wrap items-center gap-2">
        {colors.map((c, i) => (
          <span key={i} className="inline-flex items-center gap-0.5">
            <ColorField
              label={t("lighting.colorN", { n: i + 1 })}
              value={c}
              onChange={(next) => onChange(colors.map((x, j) => (j === i ? next : x)))}
            />
            {!fixed && colors.length > min && (
              <Button
                variant="ghost"
                size="icon-xs"
                aria-label={t("lighting.removeColor", { n: i + 1 })}
                onClick={() => onChange(colors.filter((_, j) => j !== i))}
              >
                <X />
              </Button>
            )}
          </span>
        ))}
        {!fixed && colors.length < max && (
          <Button
            variant="outline"
            size="sm"
            className="h-7 px-2 text-xs"
            onClick={() => onChange([...colors, colors.at(-1) ?? "#ffffff"])}
          >
            <Plus className="size-3.5" />
            {t("lighting.addColor")}
          </Button>
        )}
      </div>
    </div>
  );
}
