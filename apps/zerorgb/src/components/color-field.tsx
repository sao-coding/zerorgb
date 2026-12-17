import { useTranslation } from "react-i18next";
import { ColorPicker } from "@/components/color-picker";
import { useRecentColors } from "@/hooks/use-saved-colors";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { cn } from "cn";

/** Colour swatch that opens a popover with a picker, hex input and recently used colours. */
export function ColorField({
  value,
  onChange,
  label,
  showHex = true,
  size = "default",
  className,
}: {
  value: string;
  onChange: (hex: string) => void;
  /** Accessible name / caption of the colour (e.g. "Color 1"). */
  label?: string;
  showHex?: boolean;
  size?: "default" | "lg";
  className?: string;
}) {
  const { t } = useTranslation();
  const { recent, push } = useRecentColors();

  return (
    <Popover
      onOpenChange={(open) => {
        if (!open) push(value);
      }}
    >
      <PopoverTrigger
        aria-label={label ? t("color.labelled", { label, value }) : t("color.pick", { value })}
        className={cn(
          "group inline-flex items-center gap-2 rounded-lg border bg-background p-1 pr-2.5 text-xs outline-none transition-colors hover:bg-muted focus-visible:ring-3 focus-visible:ring-ring/50 aria-expanded:bg-muted dark:bg-input/30",
          !showHex && "pr-1",
          className,
        )}
      >
        <span
          className={cn("rounded-md ring-1 ring-foreground/20", size === "lg" ? "size-9" : "size-6")}
          style={{ background: value }}
        />
        {showHex && <span className="font-mono uppercase tabular-nums">{value}</span>}
      </PopoverTrigger>
      <PopoverContent className="w-56">
        <ColorPicker
          value={value}
          onChange={onChange}
          swatches={recent}
          swatchesLabel={recent.length > 0 ? t("color.recent") : undefined}
        />
      </PopoverContent>
    </Popover>
  );
}
