import { useTranslation } from "react-i18next";
import { ColorField } from "@/components/color-field";
import { UNIT_TEXT } from "@/components/display-live-controls";
import { ValueSlider } from "@/components/value-slider";
import { Input } from "@/components/ui/input";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { useSensors } from "@/hooks/use-sensors";
import type { HtmlThemeManifest, HtmlThemeParam } from "@/lib/html-themes";
import type { ParamValue } from "@/types/api";

interface HtmlParamsFormProps {
  manifest: HtmlThemeManifest;
  values: Record<string, ParamValue>;
  hasAnimations?: boolean;
  maxFps?: number;
  disabled?: boolean;
  onChange: (next: Record<string, ParamValue>) => void;
}

function localizedLabel(param: HtmlThemeParam, lang: string): string {
  const labels = param.label ?? {};
  return labels[lang] ?? labels.en ?? Object.values(labels)[0] ?? param.key;
}

export function HtmlParamsForm({
  manifest,
  values,
  hasAnimations,
  maxFps = 30,
  disabled,
  onChange,
}: HtmlParamsFormProps) {
  const { t, i18n } = useTranslation();
  const sensors = useSensors(true);
  const lang = i18n.language;

  const setVal = (key: string, val: ParamValue) => {
    onChange({ ...values, [key]: val });
  };

  const animationsOn = typeof values.__animations === "boolean" ? values.__animations : true;
  const defaultFps = manifest.fps ?? 10;
  const fpsMax = Math.min(30, Math.max(1, maxFps));
  const currentFps =
    typeof values.__fps === "number" ? Math.min(fpsMax, Math.max(1, values.__fps)) : Math.min(fpsMax, defaultFps);

  const params = manifest.params ?? [];

  return (
    <div className="flex flex-col gap-3">
      {params.map((p) => {
        const label = localizedLabel(p, lang);
        const val = values[p.key] ?? p.default;

        if (p.type === "color") {
          const hex = typeof val === "string" ? val : "#00e5ff";
          return (
            <div key={p.key} className="flex items-center justify-between gap-3">
              <span className="text-xs font-medium text-foreground">{label}</span>
              <ColorField label={label} value={hex} onChange={(c) => setVal(p.key, c)} />
            </div>
          );
        }

        if (p.type === "sensor") {
          const cur = typeof val === "string" ? val : "";
          const hasCur = sensors.some((s) => s.key === cur);
          return (
            <div key={p.key} className="flex flex-col gap-1.5">
              <span className="text-xs font-medium text-foreground">{label}</span>
              <Select value={cur} disabled={disabled} onValueChange={(v) => setVal(p.key, v)}>
                <SelectTrigger className="h-8 text-xs">
                  <SelectValue placeholder={t("displays.html.selectSensor")} />
                </SelectTrigger>
                <SelectContent>
                  {!hasCur && cur && (
                    <SelectItem value={cur} className="text-xs">
                      {cur}
                    </SelectItem>
                  )}
                  {sensors.map((s) => (
                    <SelectItem key={s.key} value={s.key} className="text-xs">
                      {s.label} ({Math.round(s.value)}
                      {UNIT_TEXT[s.unit] ?? ""})
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </div>
          );
        }

        if (p.type === "text") {
          const str = typeof val === "string" ? val : "";
          return (
            <div key={p.key} className="flex flex-col gap-1.5">
              <span className="text-xs font-medium text-foreground">{label}</span>
              <Input
                value={str}
                disabled={disabled}
                onChange={(e) => setVal(p.key, e.target.value)}
                className="h-8 text-xs"
              />
            </div>
          );
        }

        if (p.type === "bool") {
          const checked = Boolean(val);
          return (
            <div key={p.key} className="flex items-center justify-between gap-3">
              <span className="text-xs font-medium text-foreground">{label}</span>
              <Switch checked={checked} disabled={disabled} onCheckedChange={(c) => setVal(p.key, c)} />
            </div>
          );
        }

        if (p.type === "number") {
          const min = p.min ?? 0;
          const max = p.max ?? 100;
          const num = typeof val === "number" ? val : Number(val ?? min);
          return (
            <ValueSlider
              key={p.key}
              label={label}
              value={Number.isFinite(num) ? num : min}
              min={min}
              max={max}
              step={p.step ?? 1}
              disabled={disabled}
              onChange={(v) => setVal(p.key, v)}
            />
          );
        }

        return null;
      })}

      {hasAnimations && (
        <div className="flex flex-col gap-2.5 border-t border-border pt-2.5">
          <div className="flex items-center justify-between gap-3">
            <span className="text-xs font-medium text-foreground">{t("displays.html.animations")}</span>
            <Switch checked={animationsOn} disabled={disabled} onCheckedChange={(c) => setVal("__animations", c)} />
          </div>
          {animationsOn && (
            <ValueSlider
              label={t("displays.html.fps")}
              value={currentFps}
              min={1}
              max={fpsMax}
              step={1}
              disabled={disabled}
              onChange={(v) => setVal("__fps", v)}
            />
          )}
        </div>
      )}
    </div>
  );
}
