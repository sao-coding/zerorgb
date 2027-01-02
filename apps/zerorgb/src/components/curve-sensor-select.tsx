import { useTranslation } from "react-i18next";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectLabel,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type { CurveSensor } from "@/hooks/use-curve-sensors";

/** Temperature source of a fan curve, grouped by where it comes from. */
export function CurveSensorSelect({
  sensors,
  value,
  disabled,
  onChange,
}: {
  sensors: CurveSensor[];
  value: string;
  disabled?: boolean;
  onChange: (key: string) => void;
}) {
  const { t } = useTranslation();
  const groups = (["device", "system"] as const)
    .map((group) => ({ group, items: sensors.filter((s) => s.group === group) }))
    .filter((g) => g.items.length > 0);
  return (
    <Select
      // A sensor that is not available right now keeps its key as the label.
      items={{ [value]: value, ...Object.fromEntries(sensors.map((s) => [s.key, s.label])) }}
      value={value}
      disabled={disabled}
      onValueChange={(v) => v && onChange(v)}
    >
      <SelectTrigger className="w-full">
        <SelectValue />
      </SelectTrigger>
      <SelectContent>
        {groups.map(({ group, items }) => (
          <SelectGroup key={group}>
            <SelectLabel>{t(group === "device" ? "fans.sensorsDevice" : "fans.sensorsSystem")}</SelectLabel>
            {items.map((s) => (
              <SelectItem key={s.key} value={s.key}>
                {s.label}
              </SelectItem>
            ))}
          </SelectGroup>
        ))}
      </SelectContent>
    </Select>
  );
}
