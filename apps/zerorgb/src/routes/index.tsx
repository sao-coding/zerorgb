import { useMemo, useState, type ReactNode } from "react";
import { createFileRoute } from "@tanstack/react-router";
import { Cpu, Grid3x3, LayoutGrid, Palette, Power, Sparkles } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useTp } from "@/lib/i18n";
import { Card, CardContent, CardHeader, CardTitle } from "@/components/ui/card";
import { Slider } from "@/components/ui/slider";
import { ColorField } from "@/components/color-field";
import { ColorPicker, PRESET_COLORS } from "@/components/color-picker";
import { Segmented, type SegmentedOption } from "@/components/ui/segmented";
import { PerKeyEditor, cachedZoneColors, seedColors } from "@/components/per-key-editor";
import { ValueSlider } from "@/components/value-slider";
import { ModeTile, TILE_GRID } from "@/components/lighting-editor";
import { MasterDetail, type MasterDetailItem, type MasterDetailSubItem } from "@/components/workspace/master-detail";
import {
  ColorCorrectionSection,
  FlipSection,
  hasMirrorableZone,
  DeviceSettingsSection,
  HardwareInfoSection,
  LightingZonesSection,
} from "@/components/device-info";
import { useDebouncedCallback } from "@/hooks/use-debounced-callback";
import { useSyncedDraft } from "@/hooks/use-synced-draft";
import { DEFAULT_CORRECTION } from "@/lib/color-correction";
import { EffectParamsPanel } from "@/components/effect-params";
import { effectLabel, effectSections } from "@/lib/effect-params";
import { effectGradient, sampleModeLeds } from "@/lib/lighting-utils";
import { refreshDevices, send, useAppStore } from "@/store/app-store";
import { useSelectionStore, useWorkspaceSelection, type DetailTab } from "@/store/selection-store";
import type { DeviceSnapshot, EffectDescriptor, LightingMode, ParamValue, Target, ZoneInfo } from "@/types/api";
import { deviceIcon, deviceName } from "@/utils/device";
import { sliderValue } from "@/lib/utils";

export const Route = createFileRoute("/")({
  component: LightingWorkspacePage,
});

type LightingKind = "off" | "static" | "effect" | "hw" | "perkey";

interface LightingDraft {
  kind: LightingKind;
  color: string;
  effect: string;
  hwEffect: string;
  speed: number;
  smoothness: number;
  brightness: number;
  colors: string[];
  /** Generic parameters of a plugin effect. */
  values: Record<string, ParamValue>;
}

const DEFAULT_PALETTE = ["#ff0040", "#0080ff", "#00ff80", "#ffcc00"];

function toLightingDraft(
  mode: LightingMode | undefined,
  effects: EffectDescriptor[],
  hwEffects: EffectDescriptor[],
  hasPerKey = false,
): LightingDraft {
  const d: LightingDraft = {
    kind: "off",
    color: "#ffffff",
    effect: effects[0]?.id ?? "rainbow_wave",
    hwEffect: hwEffects[0]?.id ?? "",
    speed: 50,
    smoothness: 8,
    brightness: 100,
    colors: [],
    values: {},
  };
  if (mode?.mode === "static") return { ...d, kind: "static", color: mode.color };
  if (mode?.mode === "direct" && hasPerKey) return { ...d, kind: "perkey" };
  if (mode?.mode === "effect") {
    const isHw = mode.effect.startsWith("hw:") && hwEffects.some((e) => e.id === mode.effect);
    return {
      ...d,
      kind: isHw ? "hw" : "effect",
      effect: isHw ? d.effect : mode.effect,
      hwEffect: isHw ? mode.effect : d.hwEffect,
      speed: mode.params?.speed ?? 50,
      smoothness: mode.params?.smoothness ?? 8,
      brightness: mode.params?.brightness ?? 100,
      colors: mode.params?.colors ?? [],
      values: mode.params?.values ?? {},
    };
  }
  return d;
}

function toLightingMode(d: LightingDraft, colorCount: number): LightingMode {
  if (d.kind === "off") return { mode: "off" };
  if (d.kind === "static") return { mode: "static", color: d.color };
  if (d.kind === "perkey") return { mode: "direct", colors: [] }; // never sent: the per-key editor owns it
  const effectId = d.kind === "hw" ? d.hwEffect : d.effect;
  const colors = Array.from({ length: colorCount }, (_, i) => d.colors[i] ?? DEFAULT_PALETTE[i % 4]);
  return {
    mode: "effect",
    effect: effectId,
    params: {
      speed: d.speed,
      smoothness: d.smoothness,
      brightness: d.brightness,
      colors: colorCount > 0 ? colors : [],
      reverse: false,
      ...(d.kind === "effect" && Object.keys(d.values).length > 0 ? { values: d.values } : {}),
    },
  };
}

function LightingWorkspacePage() {
  const { t, i18n } = useTranslation();
  const tp = useTp();

  const devices = useAppStore((s) => s.devices);
  const effects = useAppStore((s) => s.effects);
  const loaded = useAppStore((s) => s.loaded);
  const [rescanning, setRescanning] = useState(false);

  const lightingDevices = useMemo(() => devices.filter((d) => d.info.zones.length > 0), [devices]);
  const validIds = useMemo(() => lightingDevices.map((d) => d.info.id), [lightingDevices]);
  const { selected, set } = useWorkspaceSelection("lighting", validIds);
  // Zone scope inside the selected device: "device" | "g:<group id>" | <zone id>, plus a fan inside a group.
  const [scopeState, setScopeState] = useState({ key: "", zone: "device", fan: "all" });
  const zoneScope = scopeState.key === selected ? scopeState.zone : "device";
  const fanScope = scopeState.key === selected ? scopeState.fan : "all";
  const setScope = (zone: string, fan: string) => setScopeState({ key: selected, zone, fan });

  const selectedDevice = useMemo(
    () => (selected === "all" ? undefined : lightingDevices.find((d) => d.info.id === selected)),
    [lightingDevices, selected],
  );
  const targetDevices = useMemo(
    () => (selectedDevice ? [selectedDevice] : lightingDevices),
    [selectedDevice, lightingDevices],
  );

  const rescan = async () => {
    setRescanning(true);
    try {
      await send({ cmd: "rescan" });
      await refreshDevices();
    } finally {
      setRescanning(false);
    }
  };

  const describeMode = (d: DeviceSnapshot): string => {
    const zone = d.info.zones[0];
    const mode = zone ? d.lighting[zone.id]?.mode : undefined;
    if (!mode || mode.mode === "off") return t("lighting.off");
    if (mode.mode === "static") return t("lighting.static");
    if (mode.mode === "direct") return t("lighting.direct");
    const hw = zone?.hardware_effects?.find((e) => e.id === mode.effect);
    if (mode.effect.startsWith("hw:")) {
      return tp(d.info.plugin_id, `effect.${mode.effect}.name`, hw?.name ?? mode.effect);
    }
    const sw = effects.find((e) => e.id === mode.effect);
    return sw?.meta
      ? effectLabel(sw, i18n.language)
      : t(`effect.${mode.effect}.name`, { defaultValue: sw?.name ?? mode.effect });
  };

  const scope = resolveScope(selectedDevice, zoneScope, fanScope);
  const pluginId = selectedDevice?.info.plugin_id;
  const groupLabel = (g: { id: string; name: string }) => tp(pluginId, `group.${g.id}`, g.name);
  const zoneLabel = (z: ZoneInfo) => tp(pluginId, `zone.${z.id}`, z.name);

  const subItemsFor = (d: DeviceSnapshot): MasterDetailSubItem[] | undefined => {
    if (d.info.zones.length < 2) return undefined;
    const subs: MasterDetailSubItem[] = [];
    for (const g of scope.groups) {
      const gKey = `g:${g.id}`;
      subs.push({
        key: gKey,
        label: groupLabel(g),
        depth: 0,
        selected: scope.effectiveScope === gKey && scope.effectiveFan === "all",
        onSelect: () => setScope(gKey, "all"),
      });
      if (scope.activeGroup?.id === g.id) {
        for (const z of scope.groupZones) {
          subs.push({
            key: `z:${z.id}`,
            label: zoneLabel(z),
            depth: 1,
            selected: scope.effectiveFan === z.id,
            onSelect: () => setScope(gKey, z.id),
          });
        }
      }
    }
    for (const z of d.info.zones.filter((x) => !x.group)) {
      subs.push({
        key: `z:${z.id}`,
        label: zoneLabel(z),
        depth: 0,
        selected: scope.effectiveScope === z.id,
        onSelect: () => setScope(z.id, "all"),
      });
    }
    return subs;
  };

  const listItems: MasterDetailItem[] = lightingDevices.map((d) => {
    const firstZone = d.info.zones[0];
    const firstMode = firstZone ? d.lighting[firstZone.id]?.mode : undefined;
    const leds = sampleModeLeds(firstMode, firstZone?.led_count ?? 1, 12);
    return {
      key: d.info.id,
      label: deviceName(tp, d.info),
      sublabel: describeMode(d),
      icon: deviceIcon(d),
      errorMessage: d.status.state === "error" ? d.status.message : undefined,
      subItems: d.info.id === selected ? subItemsFor(d) : undefined,
      trailing: (
        <div className="flex h-[6px] w-[56px] gap-[1.5px]" aria-hidden>
          {leds.cells.map((c, idx) => (
            <span key={idx} className="h-full min-w-px flex-1 rounded-[1.5px]" style={{ background: c }} />
          ))}
        </div>
      ),
    };
  });

  const scopeLabel = scope.activeZone
    ? scope.activeGroup
      ? `${groupLabel(scope.activeGroup)} · ${zoneLabel(scope.activeZone)}`
      : zoneLabel(scope.activeZone)
    : scope.activeGroup
      ? groupLabel(scope.activeGroup)
      : undefined;
  const detailTitle = selectedDevice
    ? [deviceName(tp, selectedDevice.info), scopeLabel].filter(Boolean).join(" · ")
    : t("workspace.allDevices");
  const detailSubtitle = selectedDevice
    ? `${selectedDevice.status.state === "online" ? t("common.online") : t("common.error")} · ${selectedDevice.info.vendor}`
    : t("lighting.applyAllSubtitle", { count: lightingDevices.length });
  const detailIcon = selectedDevice ? deviceIcon(selectedDevice) : LayoutGrid;
  const tab = useSelectionStore((s) => s.lightingTab);
  const setTab = useSelectionStore((s) => s.setLightingTab);

  return (
    <MasterDetail
      title={t("nav.lighting")}
      loaded={loaded}
      rescanning={rescanning}
      onRescan={() => void rescan()}
      allLabel={t("workspace.allDevices")}
      allCountText={t("overview.deviceCount", { count: lightingDevices.length })}
      items={listItems}
      selectedKey={selected}
      onSelect={(key) => {
        set(key);
        setScopeState({ key, zone: "device", fan: "all" });
      }}
      detailTitle={detailTitle}
      detailSubtitle={detailSubtitle}
      detailIcon={detailIcon}
      detailError={selectedDevice?.status.state === "error" ? selectedDevice.status.message : undefined}
      emptyState={
        devices.length === 0 ? (
          <EmptyState />
        ) : (
          <p className="py-12 text-center text-sm text-muted-foreground">{t("lighting.noDevices")}</p>
        )
      }
      tabs={[
        { value: "lighting", label: t("lighting.tabLighting") },
        { value: "device", label: t("lighting.tabDevice") },
      ]}
      tab={tab}
      onTabChange={(v) => setTab(v as DetailTab)}
      controls={
        <LightingControls
          key={selected}
          scope={scope}
          selectedKey={selected}
          selectedDevice={selectedDevice}
          targetDevices={targetDevices}
          effects={effects}
        />
      }
      infoSections={
        selectedDevice ? (
          <>
            <LightingZonesSection device={selectedDevice} />
            <ColorCorrectionSection
              key={`cc-${selectedDevice.info.id}`}
              device={selectedDevice}
              uncorrectable={selectedDevice.info.zones.some((z) => selectedDevice.lighting[z.id]?.uncorrectable)}
            />
            {hasMirrorableZone(selectedDevice) && <FlipSection device={selectedDevice} />}
            <DeviceSettingsSection device={selectedDevice} />
            <HardwareInfoSection device={selectedDevice} />
          </>
        ) : undefined
      }
    />
  );
}

interface ResolvedScope {
  groups: { id: string; name: string }[];
  activeGroup?: { id: string; name: string };
  groupZones: ZoneInfo[];
  activeZone?: ZoneInfo;
  /** "device" | "g:<group id>" | <zone id> */
  effectiveScope: string;
  /** Zone id within the active group, or "all". */
  effectiveFan: string;
  scopeZones: ZoneInfo[];
}

/** Resolves the zone/fan scope state against a device (falls back to the whole device when stale). */
function resolveScope(device: DeviceSnapshot | undefined, zoneScope: string, fanScope: string): ResolvedScope {
  const zones = device?.info.zones ?? [];
  const groups = zones.reduce<{ id: string; name: string }[]>((acc, z) => {
    const g = z.group;
    if (g && !acc.some((x) => x.id === g.id)) acc.push(g);
    return acc;
  }, []);
  const activeGroup = zoneScope.startsWith("g:") ? groups.find((g) => `g:${g.id}` === zoneScope) : undefined;
  const groupZones = activeGroup ? zones.filter((z) => z.group?.id === activeGroup.id) : [];
  const activeZone = !device
    ? undefined
    : activeGroup
      ? groupZones.find((z) => z.id === fanScope)
      : zones.find((z) => z.id === zoneScope);
  return {
    groups,
    activeGroup,
    groupZones,
    activeZone,
    effectiveScope: activeGroup ? zoneScope : activeZone ? activeZone.id : "device",
    effectiveFan: activeGroup && activeZone ? activeZone.id : "all",
    scopeZones: activeZone ? [activeZone] : activeGroup ? groupZones : zones,
  };
}

function LightingControls({
  selectedKey,
  selectedDevice,
  targetDevices,
  effects,
  scope,
}: {
  selectedKey: string;
  selectedDevice?: DeviceSnapshot;
  targetDevices: DeviceSnapshot[];
  effects: EffectDescriptor[];
  scope: ResolvedScope;
}) {
  const { t } = useTranslation();

  const zones = selectedDevice?.info.zones ?? [];
  const { activeGroup, activeZone, effectiveScope, effectiveFan, scopeZones } = scope;

  const targets: Target[] = selectedDevice
    ? activeZone || activeGroup
      ? scopeZones.map((z) => ({ type: "zone", device: selectedDevice.info.id, zone: z.id }))
      : [{ type: "device", device: selectedDevice.info.id }]
    : [{ type: "all" }];
  const target = targets[0];

  // The zone the per-key editor works on: the chosen zone, or the only zone of the device.
  const ledZone: ZoneInfo | undefined = selectedDevice
    ? (activeZone ?? (zones.length === 1 ? zones[0] : undefined))
    : undefined;

  const singleHwEffects = selectedDevice ? (scopeZones[0]?.hardware_effects ?? []) : [];

  const zoneModes = selectedDevice
    ? scopeZones.map((z) => selectedDevice.lighting[z.id]?.mode).filter((m): m is LightingMode => Boolean(m))
    : targetDevices.flatMap((d) =>
        d.info.zones.map((z) => d.lighting[z.id]?.mode).filter((m): m is LightingMode => Boolean(m)),
      );

  const anyUncorrectable = selectedDevice
    ? scopeZones.some((z) => selectedDevice.lighting[z.id]?.uncorrectable)
    : targetDevices.some((d) => d.info.zones.some((z) => d.lighting[z.id]?.uncorrectable));

  // White balance temperature across targetDevices (preserving each device's gains)
  const targetIds = targetDevices.map((d) => d.info.id);
  const temps = targetDevices.map((d) => d.color_correction?.temperature_k ?? DEFAULT_CORRECTION.temperature_k);
  const tempMixed = temps.length > 1 && new Set(temps).size > 1;
  const firstTempClamped = Math.min(9000, Math.max(2700, temps[0] ?? 6500));
  const [wbTemp, setWbTemp] = useSyncedDraft(firstTempClamped, {
    enabled: targetIds.length > 0 && !tempMixed,
  });

  const commitWb = useDebouncedCallback((tempK: number) => {
    const latestDevices = useAppStore.getState().devices;
    for (const devId of targetIds) {
      const snap = latestDevices.find((d) => d.info.id === devId);
      const prev = snap?.color_correction ?? DEFAULT_CORRECTION;
      void send(
        {
          cmd: "set_color_correction",
          device: devId,
          correction: { ...prev, temperature_k: tempK },
        },
        devId,
      );
    }
  }, 100);

  const whiteBalance = (
    <div className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-xs font-medium text-text-secondary">{t("lighting.whiteBalance.temperature")}</span>
        <div className="flex items-center gap-2">
          {tempMixed && <span className="text-xs text-muted-foreground">{t("lighting.whiteBalance.mixed")}</span>}
          <span className="font-mono text-xs text-foreground tabular-nums">{wbTemp} K</span>
        </div>
      </div>
      <Slider
        aria-label={t("lighting.whiteBalance.temperature")}
        min={2700}
        max={9000}
        step={100}
        disabled={targetIds.length === 0}
        value={[wbTemp]}
        onValueChange={(v) => {
          const k = sliderValue(v);
          setWbTemp(k);
          commitWb(k);
        }}
      />
      {anyUncorrectable && (
        <p className="text-xs text-muted-foreground">{t("lighting.whiteBalance.uncorrectableHint")}</p>
      )}
    </div>
  );

  return (
    <LightingModeEditor
      key={`${selectedKey}::${effectiveScope}::${effectiveFan}`}
      target={target}
      targets={targets}
      zoneModes={zoneModes}
      effects={effects}
      singleHwEffects={singleHwEffects}
      singlePluginId={selectedDevice?.info.plugin_id}
      ledZone={ledZone && (ledZone.led_info?.length ?? 0) > 0 ? ledZone : undefined}
      realtimeWhole={Boolean(ledZone?.realtime_whole)}
      deviceId={selectedDevice?.info.id}
      disabled={targetDevices.length === 0}
      whiteBalance={whiteBalance}
    />
  );
}

function LightingModeEditor({
  target,
  targets,
  zoneModes,
  effects,
  singleHwEffects,
  singlePluginId,
  ledZone,
  realtimeWhole,
  deviceId,
  disabled,
  whiteBalance,
}: {
  target: Target;
  /** Every target the mode is sent to (one per zone when a zone group is chosen). */
  targets: Target[];
  zoneModes: LightingMode[];
  effects: EffectDescriptor[];
  singleHwEffects: EffectDescriptor[];
  singlePluginId?: string;
  /** Zone with per-LED metadata: enables the per-key view. */
  ledZone?: ZoneInfo;
  /** Software effects on this zone show as one colour for the whole zone. */
  realtimeWhole: boolean;
  deviceId?: string;
  disabled: boolean;
  /** Color temperature control; shown inside the parameters card, or on its own for Off / Per-key. */
  whiteBalance: ReactNode;
}) {
  const { t, i18n } = useTranslation();
  const tp = useTp();

  const firstMode = zoneModes[0];
  const sharedMode =
    firstMode && zoneModes.every((m) => JSON.stringify(m) === JSON.stringify(firstMode)) ? firstMode : undefined;

  const [draft, setDraft] = useSyncedDraft(
    toLightingDraft(sharedMode ?? firstMode, effects, singleHwEffects, ledZone !== undefined),
    { enabled: sharedMode !== undefined },
  );

  const [perKeySeed, setPerKeySeed] = useState<LightingMode | undefined>();
  const [perKeyRead, setPerKeyRead] = useState(false);
  const allEffects = [...effects, ...singleHwEffects];
  const activeEffectId = draft.kind === "hw" ? draft.hwEffect : draft.effect;
  const fx = allEffects.find((e) => e.id === activeEffectId);

  const commitLighting = useDebouncedCallback((d: LightingDraft) => {
    if (disabled || d.kind === "perkey") return;
    const id = d.kind === "hw" ? d.hwEffect : d.effect;
    const f = allEffects.find((e) => e.id === id);
    const mode = toLightingMode(d, f?.color_count ?? 0);
    const devId = target.type === "all" ? undefined : target.device;
    for (const tg of targets) void send({ cmd: "set_lighting", target: tg, mode }, devId);
  }, 100);

  const updateDraft = (patch: Partial<LightingDraft>) => {
    const next = { ...draft, ...patch };
    setDraft(next);
    commitLighting(next);
  };

  const selectKind = (kind: LightingKind) => {
    if (kind === "perkey") {
      if (!ledZone || !deviceId) return;
      // Only open the editor: nothing is written until the user presses Apply. The draft is
      // held (settle: false) so it does not snap back to the server mode meanwhile.
      const cur: LightingMode | undefined =
        draft.kind === "static" ? { mode: "static", color: draft.color } : firstMode;
      const count = ledZone.led_info?.length ?? 0;
      const saved = cur?.mode === "direct" && cur.colors.length === count;
      const colors = saved
        ? seedColors(cur, count)
        : (cachedZoneColors(deviceId, ledZone.id, count) ?? seedColors(cur, count));
      setPerKeyRead(!saved);
      setPerKeySeed({ mode: "direct", colors });
      commitLighting.cancel();
      setDraft({ ...draft, kind }, { settle: false });
    } else if (kind === "hw" && !draft.hwEffect && singleHwEffects[0]) {
      updateDraft({ kind, hwEffect: singleHwEffects[0].id });
    } else {
      updateDraft({ kind });
    }
  };

  const effectName = (e: EffectDescriptor) =>
    e.meta
      ? effectLabel(e, i18n.language)
      : e.id.startsWith("hw:")
        ? tp(singlePluginId, `effect.${e.id}.name`, e.name)
        : t(`effect.${e.id}.name`, { defaultValue: e.name });

  const paramLabel = (e: EffectDescriptor | undefined, param: string, fallback: string) =>
    e?.id.startsWith("hw:")
      ? tp(singlePluginId, `effect.${e.id}.param.${param}`, fallback)
      : e
        ? t(`effect.${e.id}.param.${param}`, { defaultValue: fallback })
        : fallback;

  const paletteCount = draft.kind === "effect" || draft.kind === "hw" ? (fx?.color_count ?? 0) : 0;
  const paletteColor = (i: number) => draft.colors[i] ?? DEFAULT_PALETTE[i % 4];
  const isEffect = draft.kind === "effect" || draft.kind === "hw";

  const modeOptions: SegmentedOption<LightingKind>[] = [
    { value: "off", label: t("lighting.off"), icon: <Power /> },
    { value: "static", label: t("lighting.static"), icon: <Palette /> },
    {
      value: "effect",
      label: t("lighting.effect"),
      icon: <Sparkles />,
      disabled: effects.length === 0,
      title: effects.length === 0 ? t("lighting.noEffects") : undefined,
    },
  ];
  if (singleHwEffects.length > 0) modeOptions.push({ value: "hw", label: t("lighting.hwBuiltin"), icon: <Cpu /> });
  if (ledZone) modeOptions.push({ value: "perkey", label: t("lighting.perKey"), icon: <Grid3x3 /> });

  // The built-in "static" effect is covered by the Static mode, so it is not listed again.
  const gridEffects = draft.kind === "hw" ? singleHwEffects : effects.filter((e) => e.id !== "static");

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-sm font-medium text-foreground">{t("lighting.mode")}</span>
        <div className="max-w-full overflow-x-auto">
          <Segmented<LightingKind>
            ariaLabel={t("lighting.mode")}
            value={draft.kind}
            disabled={disabled}
            onChange={selectKind}
            options={modeOptions}
          />
        </div>
      </div>

      {draft.kind === "perkey" && ledZone && deviceId && (
        <PerKeyEditor
          key={ledZone.id}
          zone={ledZone}
          target={target}
          deviceId={deviceId}
          seedMode={perKeySeed ?? sharedMode}
          deviceMode={sharedMode}
          readOnOpen={perKeyRead}
          disabled={disabled}
        />
      )}

      {draft.kind === "off" && <p className="text-xs text-muted-foreground">{t("lighting.offHint")}</p>}

      {draft.kind === "static" && (
        <ColorPicker
          value={draft.color}
          onChange={(c) => updateDraft({ color: c })}
          swatches={PRESET_COLORS}
          disabled={disabled}
          className="max-w-xs"
        />
      )}

      {isEffect && (
        <div className="flex flex-col gap-4">
          <div
            role="radiogroup"
            aria-label={draft.kind === "hw" ? t("lighting.hwBuiltin") : t("lighting.effects")}
            className="flex flex-col gap-3"
          >
            {effectSections(gridEffects, i18n.language).map((section) => (
              <div key={section.title || "_"} className="flex flex-col gap-1.5">
                {section.title && <span className="text-xs text-muted-foreground">{section.title}</span>}
                <div className={TILE_GRID}>
                  {section.effects.map((e) => (
                    <ModeTile
                      key={e.id}
                      name={effectName(e)}
                      swatch={
                        <span
                          aria-hidden
                          className="h-3 w-6 shrink-0 rounded-[2px]"
                          style={{ background: effectGradient(e) }}
                        />
                      }
                      on={e.id === activeEffectId}
                      disabled={disabled}
                      onClick={() =>
                        draft.kind === "hw"
                          ? updateDraft({ hwEffect: e.id })
                          : updateDraft({ effect: e.id, values: {} })
                      }
                    />
                  ))}
                </div>
              </div>
            ))}
          </div>

          {draft.kind === "effect" && realtimeWhole && (
            <p className="text-xs text-muted-foreground">{t("lighting.realtimeWholeHint")}</p>
          )}

          <div className="flex flex-col gap-4 rounded-lg bg-muted/40 p-4">
            <div className="grid gap-x-6 gap-y-4 sm:grid-cols-2">
              <ValueSlider
                label={paramLabel(fx, "brightness", t("lighting.brightness"))}
                value={draft.brightness}
                disabled={disabled}
                onChange={(v) => updateDraft({ brightness: v })}
              />
              {(fx?.uses_speed ?? true) && (
                <ValueSlider
                  label={paramLabel(fx, "speed", t("lighting.speed"))}
                  value={draft.speed}
                  disabled={disabled}
                  onChange={(v) => updateDraft({ speed: v })}
                />
              )}
              {fx?.uses_smoothness && (
                <ValueSlider
                  label={paramLabel(fx, "smoothness", t("lighting.smoothness"))}
                  value={draft.smoothness}
                  min={1}
                  max={16}
                  unit=""
                  disabled={disabled}
                  onChange={(v) => updateDraft({ smoothness: v })}
                />
              )}
            </div>

            {fx?.meta && (
              <EffectParamsPanel
                key={fx.id}
                specs={fx.meta.params}
                values={draft.values}
                onChange={(values) => updateDraft({ values })}
              />
            )}

            {paletteCount > 0 && (
              <div className="flex flex-col gap-1.5">
                <span className="text-sm font-medium">{paramLabel(fx, "colors", t("lighting.palette"))}</span>
                <div className="flex flex-wrap gap-1.5">
                  {Array.from({ length: paletteCount }, (_, i) => (
                    <ColorField
                      key={i}
                      showHex={false}
                      label={t("lighting.colorN", { n: i + 1 })}
                      value={paletteColor(i)}
                      onChange={(c) => {
                        const colors = Array.from({ length: paletteCount }, (_c, j) => paletteColor(j));
                        colors[i] = c;
                        updateDraft({ colors });
                      }}
                    />
                  ))}
                </div>
              </div>
            )}

            <div className="border-t border-border pt-3">{whiteBalance}</div>
          </div>
        </div>
      )}

      {!isEffect && <div className="border-t border-border pt-3">{whiteBalance}</div>}
    </div>
  );
}

function EmptyState() {
  const { t } = useTranslation();
  return (
    <Card>
      <CardHeader>
        <CardTitle>{t("overview.emptyTitle")}</CardTitle>
      </CardHeader>
      <CardContent className="flex flex-col gap-2 text-sm text-muted-foreground">
        <p>{t("overview.emptyHint")}</p>
        <pre className="overflow-x-auto rounded-md bg-muted p-2 font-mono text-xs text-foreground">
          {"ZERORGB_DEMO=1\nZERORGB_PLUGIN_DIRS=<repo>\\examples\\plugins"}
        </pre>
        <p>{t("overview.emptyRestart")}</p>
      </CardContent>
    </Card>
  );
}
