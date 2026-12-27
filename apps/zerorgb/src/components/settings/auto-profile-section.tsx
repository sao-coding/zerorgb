import { useEffect, useMemo, useState } from "react";
import { AppWindow, Plus, RefreshCw, Trash2 } from "lucide-react";
import { useTranslation } from "react-i18next";
import { SectionCard } from "@/components/section-card";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { ForegroundHelperRow } from "@/components/settings/foreground-helper-row";
import { errorMessage, getAutoProfileConfig, listRunningProcesses, setAutoProfileConfig } from "@/lib/api";
import { notify } from "@/lib/notify";
import { useAppStore } from "@/store/app-store";
import type { AutoProfileConfig } from "@/types/api";

const DEFAULT_CONFIG: AutoProfileConfig = { rules: [], off_on_display_sleep: false, off_on_lock: false };

export function AutoProfileSection() {
  const { t } = useTranslation();
  const profiles = useAppStore((s) => s.profiles);
  const needsHelper = useAppStore((s) => s.platform.foreground_helper);
  const canWatchLock = useAppStore((s) => s.platform.session_lock_watch);
  const [config, setConfig] = useState<AutoProfileConfig>(DEFAULT_CONFIG);
  const [processes, setProcesses] = useState<string[]>([]);
  const [newExe, setNewExe] = useState("");
  const [newProfileId, setNewProfileId] = useState("");
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState(false);

  const refreshProcesses = async () => {
    try {
      setProcesses(await listRunningProcesses());
    } catch (e) {
      notify.error(errorMessage(e));
    }
  };

  useEffect(() => {
    let active = true;
    void getAutoProfileConfig()
      .then((cfg) => {
        if (!active) return;
        setConfig(cfg);
        setLoaded(true);
      })
      .catch((e) => active && notify.error(errorMessage(e)));
    void listRunningProcesses()
      .then((list) => {
        if (active) setProcesses(list);
      })
      .catch(() => {});
    return () => {
      active = false;
    };
  }, []);

  const profileItems = useMemo(() => Object.fromEntries(profiles.map((p) => [p.id, p.name])), [profiles]);
  const processItems = useMemo(() => Object.fromEntries(processes.map((p) => [p, p])), [processes]);

  const save = async (next: AutoProfileConfig) => {
    setBusy(true);
    try {
      const saved = await setAutoProfileConfig(next);
      setConfig(saved);
      notify.success(t("settings.autoProfile.saved"));
    } catch (e) {
      notify.error(errorMessage(e));
    } finally {
      setBusy(false);
    }
  };

  const addRule = () => {
    const exe = newExe.trim();
    if (!exe || !newProfileId) return;
    if (config.rules.some((r) => r.exe.toLowerCase() === exe.toLowerCase())) {
      notify.error(t("settings.autoProfile.duplicateExe", { exe }));
      return;
    }
    const next: AutoProfileConfig = {
      ...config,
      rules: [...config.rules, { exe, profile_id: newProfileId }],
    };
    setNewExe("");
    void save(next);
  };

  const updateRuleProfile = (index: number, profileId: string) => {
    const rules = config.rules.map((r, i) => (i === index ? { ...r, profile_id: profileId } : r));
    void save({ ...config, rules });
  };

  const deleteRule = (index: number) => {
    const rules = config.rules.filter((_, i) => i !== index);
    void save({ ...config, rules });
  };

  return (
    <SectionCard
      title={t("settings.autoProfile.title")}
      description={t("settings.autoProfile.description")}
      icon={<AppWindow />}
    >
      <div className="flex flex-col gap-4">
        <div className="flex items-center justify-between gap-4">
          <div className="flex flex-col gap-0.5">
            <Label htmlFor="off-on-display-sleep" className="text-xs font-medium">
              {t("settings.autoProfile.offOnDisplaySleep")}
            </Label>
            <p className="text-xs text-muted-foreground">{t("settings.autoProfile.offOnDisplaySleepHint")}</p>
          </div>
          <Switch
            id="off-on-display-sleep"
            checked={config.off_on_display_sleep}
            disabled={!loaded || busy}
            onCheckedChange={(checked) => void save({ ...config, off_on_display_sleep: checked })}
          />
        </div>

        {canWatchLock && (
          <div className="flex items-center justify-between gap-4">
            <div className="flex flex-col gap-0.5">
              <Label htmlFor="off-on-lock" className="text-xs font-medium">
                {t("settings.autoProfile.offOnLock")}
              </Label>
              <p className="text-xs text-muted-foreground">{t("settings.autoProfile.offOnLockHint")}</p>
            </div>
            <Switch
              id="off-on-lock"
              checked={config.off_on_lock}
              disabled={!loaded || busy}
              onCheckedChange={(checked) => void save({ ...config, off_on_lock: checked })}
            />
          </div>
        )}

        <div className="flex flex-col gap-2 border-t border-border pt-3">
          <span className="text-xs font-medium">{t("settings.autoProfile.rules")}</span>
          {config.rules.length === 0 ? (
            <p className="text-xs text-muted-foreground">{t("settings.autoProfile.noRules")}</p>
          ) : (
            <div className="flex flex-col gap-1.5">
              {config.rules.map((rule, index) => {
                const known = profiles.some((p) => p.id === rule.profile_id);
                const items = known
                  ? profileItems
                  : { ...profileItems, [rule.profile_id]: t("settings.autoProfile.missingProfile") };
                return (
                  <div key={rule.exe} className="flex items-center gap-2">
                    <code className="min-w-0 flex-1 truncate rounded bg-muted px-2 py-1 font-mono text-xs">
                      {rule.exe}
                    </code>
                    <Select
                      items={items}
                      value={rule.profile_id}
                      disabled={!loaded || busy}
                      onValueChange={(v) => v && updateRuleProfile(index, v)}
                    >
                      <SelectTrigger className="w-44" size="sm" aria-label={t("settings.autoProfile.selectProfile")}>
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent>
                        {!known && (
                          <SelectItem value={rule.profile_id}>{t("settings.autoProfile.missingProfile")}</SelectItem>
                        )}
                        {profiles.map((p) => (
                          <SelectItem key={p.id} value={p.id}>
                            {p.name}
                          </SelectItem>
                        ))}
                      </SelectContent>
                    </Select>
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      disabled={busy}
                      aria-label={t("settings.autoProfile.deleteRule")}
                      onClick={() => deleteRule(index)}
                    >
                      <Trash2 className="size-3.5" />
                    </Button>
                  </div>
                );
              })}
            </div>
          )}

          <div className="mt-1 flex flex-wrap items-center gap-2">
            <Input
              value={newExe}
              onChange={(e) => setNewExe(e.target.value)}
              placeholder={t("settings.autoProfile.exePlaceholder")}
              className="h-8 w-40 font-mono text-xs"
              disabled={!loaded || busy}
              onKeyDown={(e) => {
                if (e.key === "Enter") addRule();
              }}
            />
            <Select
              items={processItems}
              value=""
              disabled={!loaded || busy || processes.length === 0}
              onValueChange={(v) => {
                if (v) setNewExe(v);
              }}
            >
              <SelectTrigger className="w-44" size="sm" aria-label={t("settings.autoProfile.pickRunning")}>
                <SelectValue placeholder={t("settings.autoProfile.pickRunning")} />
              </SelectTrigger>
              <SelectContent>
                {processes.map((proc) => (
                  <SelectItem key={proc} value={proc}>
                    {proc}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <Button
              variant="outline"
              size="icon-sm"
              disabled={busy}
              aria-label={t("settings.autoProfile.refreshProcesses")}
              title={t("settings.autoProfile.refreshProcesses")}
              onClick={() => void refreshProcesses()}
            >
              <RefreshCw className="size-3.5" />
            </Button>
            <Select
              items={profileItems}
              value={newProfileId}
              disabled={!loaded || busy || profiles.length === 0}
              onValueChange={(v) => v && setNewProfileId(v)}
            >
              <SelectTrigger className="w-44" size="sm" aria-label={t("settings.autoProfile.selectProfile")}>
                <SelectValue placeholder={t("settings.autoProfile.selectProfile")} />
              </SelectTrigger>
              <SelectContent>
                {profiles.map((p) => (
                  <SelectItem key={p.id} value={p.id}>
                    {p.name}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <Button
              variant="outline"
              size="sm"
              disabled={!loaded || busy || !newExe.trim() || !newProfileId}
              onClick={addRule}
            >
              <Plus /> {t("settings.autoProfile.add")}
            </Button>
          </div>
        </div>

        {needsHelper && <ForegroundHelperRow />}
      </div>
    </SectionCard>
  );
}
