import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { SectionCard } from "@/components/section-card";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { errorMessage, storeGetSettings, storeSetSettings } from "@/lib/api";
import { notify } from "@/lib/notify";
import type { StoreSettingsView } from "@/types/api";

/** "Check for plugin updates on startup" and the advanced index URL. */
export function StoreSettingsCard({ onSaved }: { onSaved: () => void }) {
  const { t } = useTranslation();
  const [cfg, setCfg] = useState<StoreSettingsView | null>(null);
  const [url, setUrl] = useState("");

  useEffect(() => {
    void storeGetSettings()
      .then((s) => {
        setCfg(s);
        setUrl(s.index_url ?? "");
      })
      .catch((e) => notify.error(errorMessage(e)));
  }, []);

  if (!cfg) return null;

  const save = async (next: Partial<StoreSettingsView>) => {
    const merged = { ...cfg, ...next };
    try {
      await storeSetSettings({
        check_updates_on_startup: merged.check_updates_on_startup,
        index_url: merged.index_url,
        auto_check_app_updates: merged.auto_check_app_updates,
      });
      setCfg(merged);
      onSaved();
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  const trimmed = url.trim();
  const dirty = trimmed !== (cfg.index_url ?? "");

  return (
    <SectionCard title={t("plugins.store.settings")}>
      <div className="flex items-center justify-between gap-3">
        <Label htmlFor="store-startup" className="text-sm font-normal">
          {t("plugins.store.checkOnStartup")}
        </Label>
        <Switch
          id="store-startup"
          checked={cfg.check_updates_on_startup}
          onCheckedChange={(v) => void save({ check_updates_on_startup: v })}
        />
      </div>
      <div className="flex flex-col gap-1.5">
        <Label htmlFor="store-url" className="text-sm font-normal">
          {t("plugins.store.indexUrl")}
        </Label>
        <div className="flex gap-2">
          <Input
            id="store-url"
            value={url}
            placeholder={cfg.default_index_url}
            onChange={(e) => setUrl(e.target.value)}
            className="font-mono text-xs"
            spellCheck={false}
          />
          <Button size="sm" disabled={!dirty} onClick={() => void save({ index_url: trimmed === "" ? null : trimmed })}>
            {t("plugins.store.save")}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            disabled={cfg.index_url === null && url === ""}
            onClick={() => {
              setUrl("");
              void save({ index_url: null });
            }}
          >
            {t("plugins.store.resetUrl")}
          </Button>
        </div>
        <p className="text-xs text-muted-foreground">{t("plugins.store.indexUrlHint")}</p>
      </div>
    </SectionCard>
  );
}
