import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/ui/button";
import { errorMessage, getForegroundHelper, installForegroundHelper } from "@/lib/api";
import { notify } from "@/lib/notify";
import type { ForegroundHelper } from "@/types/api";

/** GNOME on Wayland names the focused window only to its own extensions; offers to install ours. */
export function ForegroundHelperRow() {
  const { t } = useTranslation();
  const [helper, setHelper] = useState<ForegroundHelper>("unneeded");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let active = true;
    void getForegroundHelper()
      .then((h) => active && setHelper(h))
      .catch(() => {});
    return () => {
      active = false;
    };
  }, []);

  if (helper === "unneeded" || helper === "active") return null;

  const install = async () => {
    setBusy(true);
    try {
      setHelper(await installForegroundHelper());
    } catch (e) {
      notify.error(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex items-center justify-between gap-4 border-t border-border pt-3">
      <p className="text-xs text-muted-foreground">
        {helper === "relogin" ? t("settings.autoProfile.gnomeRelogin") : t("settings.autoProfile.gnomeHint")}
      </p>
      {helper === "missing" && (
        <Button variant="outline" size="sm" className="shrink-0" disabled={busy} onClick={() => void install()}>
          {t("settings.autoProfile.gnomeInstall")}
        </Button>
      )}
    </div>
  );
}
