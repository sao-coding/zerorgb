import { useTranslation } from "react-i18next";
import { Badge } from "@/components/ui/badge";

/** Permission chips; the title explains what the permission allows. */
export function PermissionBadges({ permissions }: { permissions: string[] }) {
  const { t } = useTranslation();
  if (permissions.length === 0) return null;
  return (
    <div className="flex flex-wrap gap-1">
      {permissions.map((p) => (
        <Badge key={p} variant="outline" title={t(`plugins.permission.${p}`, { defaultValue: p })}>
          {p}
        </Badge>
      ))}
    </div>
  );
}
