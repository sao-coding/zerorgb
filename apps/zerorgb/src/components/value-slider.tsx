import { useId, useState } from "react";
import { Slider } from "@/components/ui/slider";
import { cn } from "cn";
import { sliderValue } from "@/lib/utils";

/** Slider with a label, an editable numeric value and a unit. Numeric input commits on blur / Enter. */
export function ValueSlider({
  label,
  labelClassName,
  value,
  onChange,
  min = 0,
  max = 100,
  step = 1,
  unit = "%",
  disabled,
  hint,
  inline = false,
  className,
}: {
  label: string;
  labelClassName?: string;
  value: number;
  onChange: (v: number) => void;
  min?: number;
  max?: number;
  step?: number;
  unit?: string;
  disabled?: boolean;
  hint?: string;
  inline?: boolean;
  className?: string;
}) {
  const id = useId();
  // While focused the field shows what the user typed; otherwise it mirrors `value`.
  const [draft, setDraft] = useState<string | null>(null);
  const text = draft ?? String(value);

  const clamp = (n: number) => Math.min(max, Math.max(min, Math.round(n / step) * step));
  const commit = () => {
    const n = Number(text);
    if (text.trim() !== "" && Number.isFinite(n)) {
      const c = clamp(n);
      if (c !== value) onChange(c);
    }
    setDraft(null);
  };

  const numericBox = (
    <div className="flex shrink-0 items-center gap-1">
      <input
        id={id}
        inputMode="numeric"
        disabled={disabled}
        value={text}
        onFocus={() => setDraft(String(value))}
        onBlur={() => {
          commit();
        }}
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") e.currentTarget.blur();
        }}
        className="h-6 w-12 rounded-md border border-transparent bg-muted px-1.5 text-right text-xs tabular-nums outline-none focus-visible:border-ring focus-visible:ring-3 focus-visible:ring-ring/50 disabled:opacity-50"
      />
      {unit && <span className="w-4 text-xs text-muted-foreground">{unit}</span>}
    </div>
  );

  if (inline) {
    return (
      <div className={cn("flex flex-col gap-1", className)}>
        <div className="flex items-center gap-3">
          <label htmlFor={id} className={cn("shrink-0 text-xs font-medium", labelClassName)}>
            {label}
          </label>
          <Slider
            aria-label={label}
            min={min}
            max={max}
            step={step}
            disabled={disabled}
            className="min-w-0 flex-1"
            value={[Math.min(max, Math.max(min, value))]}
            onValueChange={(v) => onChange(sliderValue(v))}
          />
          {numericBox}
        </div>
        {hint && <p className="text-xs text-muted-foreground">{hint}</p>}
      </div>
    );
  }

  return (
    <div className={cn("flex flex-col gap-2", className)}>
      <div className="flex items-center justify-between gap-2">
        <label htmlFor={id} className={cn("text-sm font-medium", labelClassName)}>
          {label}
        </label>
        {numericBox}
      </div>
      <Slider
        aria-label={label}
        min={min}
        max={max}
        step={step}
        disabled={disabled}
        value={[Math.min(max, Math.max(min, value))]}
        onValueChange={(v) => onChange(sliderValue(v))}
      />
      {hint && <p className="text-xs text-muted-foreground">{hint}</p>}
    </div>
  );
}
