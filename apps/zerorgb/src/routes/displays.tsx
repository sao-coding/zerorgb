import { useMemo, useState } from "react";
import { createFileRoute } from "@tanstack/react-router";
import { CircleDot, ImageIcon, Layers, LayoutGrid, Monitor, Palette, Power, RotateCw } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useTp } from "@/lib/i18n";
import { Label } from "@/components/ui/label";
import { Segmented } from "@/components/ui/segmented";
import { Switch } from "@/components/ui/switch";
import { ColorField } from "@/components/color-field";
import { ValueSlider } from "@/components/value-slider";
import { CanvasEditor } from "@/components/canvas-editor";
import { MasterDetail, type MasterDetailItem } from "@/components/workspace/master-detail";
import { DeviceSettingsSection, HardwareInfoSection, InfoSection } from "@/components/device-info";
import { useDebouncedCallback } from "@/hooks/use-debounced-callback";
import { useSyncedDraft } from "@/hooks/use-synced-draft";
import {
  DISPLAY_FITS,
  DisplayStagePreview,
  DisplayThumbnail,
  effectiveSize,
  FitGlyph,
  MediaPicker,
  toDisplayDraft,
  toDisplayState,
  type DisplayDraft,
  type DisplayKind,
} from "@/lib/display-utils";
import { refreshDevices, send, useAppStore } from "@/store/app-store";
import { useWorkspaceSelection } from "@/store/selection-store";
import type { DeviceSnapshot, DisplayInfo, DisplayMode, DisplayStatus } from "@/types/api";
import { cn } from "cn";

export const Route = createFileRoute("/displays")({
  component: DisplaysWorkspacePage,
});

interface DisplayItem {
  key: string;
  device: DeviceSnapshot;
  info: DisplayInfo;
  status?: DisplayStatus;
}

function DisplaysWorkspacePage() {
  const { t } = useTranslation();
  const tp = useTp();

  const devices = useAppStore((s) => s.devices);
  const loaded = useAppStore((s) => s.loaded);
  const [rescanning, setRescanning] = useState(false);

  const items: DisplayItem[] = useMemo(
    () =>
      devices.flatMap((d) =>
        (d.info.displays ?? []).map((info) => ({
          key: `${d.info.id}::${info.id}`,
          device: d,
          info,
          status: d.displays?.[info.id],
        })),
      ),
    [devices],
  );

  const validKeys = useMemo(() => items.map((x) => x.key), [items]);
  const { selected, set } = useWorkspaceSelection("displays", validKeys);

  const selectedItem = useMemo(
    () => (selected === "all" ? undefined : items.find((x) => x.key === selected)),
    [items, selected],
  );
  const targetItems = useMemo(() => (selectedItem ? [selectedItem] : items), [selectedItem, items]);

  const rescan = async () => {
    setRescanning(true);
    try {
      await send({ cmd: "rescan" });
      await refreshDevices();
    } finally {
      setRescanning(false);
    }
  };

  const listItems: MasterDetailItem[] = items.map((item) => {
    const { device: d, info, status } = item;
    const dispName = tp(d.info.plugin_id, `display.${info.id}`, info.name);
    const Icon = info.shape === "circle" ? CircleDot : Monitor;
    return {
      key: item.key,
      label: dispName,
      sublabel: `${info.width} × ${info.height}`,
      icon: Icon,
      errorMessage: d.status.state === "error" ? d.status.message : undefined,
      trailing: <DisplayThumbnail info={info} mode={status?.state.mode} rotation={status?.state.rotation} />,
    };
  });

  const [displayTab, setDisplayTab] = useState<"content" | "device">("content");

  const detailTitle = selectedItem
    ? tp(selectedItem.device.info.plugin_id, `display.${selectedItem.info.id}`, selectedItem.info.name)
    : t("workspace.allDevices");
  const detailSubtitle = selectedItem
    ? `${selectedItem.device.status.state === "online" ? t("common.online") : t("common.error")} · ${selectedItem.device.info.vendor}`
    : t("displays.applyAllSubtitle", { count: items.length });
  const detailIcon = selectedItem ? (selectedItem.info.shape === "circle" ? CircleDot : Monitor) : LayoutGrid;

  return (
    <DisplaysDetail
      key={`${selected}::${targetItems.map((x) => x.key).join(",")}`}
      loaded={loaded}
      rescanning={rescanning}
      onRescan={() => void rescan()}
      listItems={listItems}
      itemsCount={items.length}
      selected={selected}
      onSelect={set}
      selectedItem={selectedItem}
      targetItems={targetItems}
      detailTitle={detailTitle}
      detailSubtitle={detailSubtitle}
      detailIcon={detailIcon}
      displayTab={displayTab}
      onDisplayTabChange={setDisplayTab}
    />
  );
}

function DisplaysDetail({
  loaded,
  rescanning,
  onRescan,
  listItems,
  itemsCount,
  selected,
  onSelect,
  selectedItem,
  targetItems,
  detailTitle,
  detailSubtitle,
  detailIcon,
  displayTab,
  onDisplayTabChange,
}: {
  loaded: boolean;
  rescanning: boolean;
  onRescan: () => void;
  listItems: MasterDetailItem[];
  itemsCount: number;
  selected: string;
  onSelect: (key: string) => void;
  selectedItem: DisplayItem | undefined;
  targetItems: DisplayItem[];
  detailTitle: string;
  detailSubtitle: string;
  detailIcon: typeof Monitor;
  displayTab: "content" | "device";
  onDisplayTabChange: (t: "content" | "device") => void;
}) {
  const { t } = useTranslation();
  const count = targetItems.length;
  const isAll = selected === "all";

  const allHaveBrightness = count > 0 && targetItems.every((x) => Boolean(x.info.has_brightness));
  const drafts = targetItems.map((x) => toDisplayDraft(x.status?.state));
  const firstDraft = drafts[0] ?? toDisplayDraft();
  const sharedDraft =
    count > 0 && drafts.every((d) => JSON.stringify(d) === JSON.stringify(firstDraft)) ? firstDraft : undefined;
  const seedDraft = sharedDraft ?? drafts.find((d) => d.kind !== "off") ?? firstDraft;

  const [draft, setDraft] = useSyncedDraft(seedDraft, {
    enabled: sharedDraft !== undefined,
  });

  const commitDisplay = (d: DisplayDraft) => {
    const baseState = toDisplayState(d);
    if (!baseState || count === 0) return;
    const latestDevices = useAppStore.getState().devices;
    for (const item of targetItems) {
      const latestState = latestDevices.find((dev) => dev.info.id === item.device.info.id)?.displays?.[item.info.id]
        ?.state;
      const currentRotation = latestState?.rotation ?? item.status?.state.rotation ?? 0;
      const currentBrightness = latestState?.brightness ?? item.status?.state.brightness ?? 80;
      const currentLayers = latestState?.hardware_layers ?? item.status?.state.hardware_layers;
      void send(
        {
          cmd: "set_display",
          device: item.device.info.id,
          display: item.info.id,
          state: {
            ...baseState,
            brightness: allHaveBrightness && isAll ? baseState.brightness : currentBrightness,
            rotation: currentRotation,
            ...(currentLayers != null ? { hardware_layers: currentLayers } : {}),
          },
        },
        item.device.info.id,
      );
    }
  };
  const commitDebounced = useDebouncedCallback(commitDisplay, 150);

  const update = (patch: Partial<DisplayDraft>, debounce = false) => {
    const next = { ...draft, ...patch };
    setDraft(next, { settle: toDisplayState(next) !== null });
    if (count === 0) return;
    if (debounce) commitDebounced(next);
    else {
      commitDebounced.cancel();
      commitDisplay(next);
    }
  };

  const first = targetItems[0];
  const previewInfo = first?.info ?? { width: 320, height: 320, shape: "rect" as const };
  const previewRotation = first?.status?.state.rotation ?? 0;
  const previewMode: DisplayMode =
    draft.kind === "media"
      ? { mode: "media", path: draft.path, fit: draft.fit }
      : (toDisplayState(draft)?.mode ?? { mode: "off" });

  const modeSegmented = (
    <Segmented<DisplayKind>
      ariaLabel={t("displays.source")}
      size="sm"
      value={draft.kind}
      disabled={count === 0}
      onChange={(kind) => update({ kind })}
      options={[
        { value: "off", label: t("displays.off"), icon: <Power /> },
        { value: "color", label: t("displays.color"), icon: <Palette /> },
        { value: "media", label: t("displays.imageGif"), icon: <ImageIcon /> },
        { value: "canvas", label: t("displays.design"), icon: <Layers /> },
      ]}
    />
  );

  const stageMeta = (
    <>
      {count > 1 && sharedDraft === undefined && (
        <p className="text-xs text-muted-foreground">{t("displays.mixedNotice")}</p>
      )}
      {isAll && (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="text-sm font-medium text-foreground">{t("displays.content")}</span>
          <div className="max-w-full overflow-x-auto">{modeSegmented}</div>
        </div>
      )}
    </>
  );

  const renderStageHeader = (stage: React.ReactNode) => (
    <div className="shrink-0 -mx-4 -mt-4 flex flex-col gap-1.5 rounded-t-[12px] border-b border-border/60 bg-panel/95 px-4 pt-2 pb-1.5 backdrop-blur-xs min-[1200px]:-mx-5 min-[1200px]:-mt-5 min-[1200px]:px-5">
      {stage}
      {stageMeta}
    </div>
  );

  const isCanvasActive = draft.kind === "canvas" && (isAll || displayTab === "content");

  const controlsNode = (
    <div className={cn("flex flex-col gap-2.5", draft.kind === "canvas" && "min-h-0 flex-1")}>
      {draft.kind !== "canvas" &&
        renderStageHeader(
          <DisplayStagePreview
            info={previewInfo}
            mode={previewMode}
            rotation={previewRotation}
            deviceId={first?.device.info.id}
            displayId={first?.info.id}
          />,
        )}

      {draft.kind === "off" && <p className="text-xs text-muted-foreground">{t("displays.offHint")}</p>}

      {draft.kind === "color" && (
        <div className="flex items-center gap-3">
          <span className="text-sm font-medium">{t("displays.colorLabel")}</span>
          <ColorField
            label={t("displays.screenColor")}
            value={draft.color}
            onChange={(c) => update({ color: c }, true)}
          />
        </div>
      )}

      {draft.kind === "canvas" && (
        <CanvasEditor
          key={`${first?.device.info.id ?? ""}::${first?.info.id ?? ""}`}
          info={previewInfo}
          rotation={previewRotation}
          deviceId={first?.device.info.id}
          displayId={first?.info.id}
          backgroundColor={draft.canvasBackgroundColor}
          background={draft.canvasBackground}
          layers={draft.canvasLayers}
          disabled={count === 0}
          stageFooter={count > 1 || isAll ? stageMeta : undefined}
          sameSizeCount={(() => {
            const targetSize = effectiveSize(previewInfo, previewRotation);
            const devs = useAppStore.getState().devices;
            let n = 0;
            for (const dev of devs) {
              for (const disp of dev.info.displays ?? []) {
                const rot = dev.displays?.[disp.id]?.state.rotation ?? 0;
                const s = effectiveSize(disp, rot);
                if (s.width === targetSize.width && s.height === targetSize.height) n++;
              }
            }
            return n;
          })()}
          onApply={(bg, layers, image) =>
            update({ canvasBackgroundColor: bg, canvasBackground: image, canvasLayers: layers })
          }
          onApplySameSize={(bg, layers, image) => {
            const targetSize = effectiveSize(previewInfo, previewRotation);
            const devs = useAppStore.getState().devices;
            for (const dev of devs) {
              for (const disp of dev.info.displays ?? []) {
                const cur = dev.displays?.[disp.id]?.state;
                const rot = cur?.rotation ?? 0;
                const s = effectiveSize(disp, rot);
                if (s.width === targetSize.width && s.height === targetSize.height) {
                  void send(
                    {
                      cmd: "set_display",
                      device: dev.info.id,
                      display: disp.id,
                      state: {
                        mode: {
                          mode: "canvas",
                          background_color: bg,
                          ...(image ? { background: image } : {}),
                          layers,
                        },
                        brightness: cur?.brightness ?? 80,
                        rotation: rot,
                        ...(cur?.hardware_layers != null ? { hardware_layers: cur.hardware_layers } : {}),
                      },
                    },
                    dev.info.id,
                  );
                }
              }
            }
          }}
        />
      )}

      {draft.kind === "media" && (
        <div className="flex flex-col gap-3">
          <MediaPicker path={draft.path} disabled={count === 0} onPick={(p) => update({ kind: "media", path: p })} />
          <div className="flex flex-wrap items-center gap-3">
            <span className="text-xs font-medium text-text-secondary">{t("displays.fit")}</span>
            <div role="radiogroup" aria-label={t("displays.fit")} className="flex flex-wrap gap-2">
              {DISPLAY_FITS.map((f) => {
                const on = draft.fit === f.value;
                return (
                  <button
                    key={f.value}
                    type="button"
                    role="radio"
                    aria-checked={on}
                    disabled={count === 0}
                    title={t(`displays.${f.key}Hint`)}
                    onClick={() => update({ fit: f.value })}
                    className={cn(
                      "inline-flex items-center gap-2 rounded-lg border px-2.5 py-1.5 text-xs font-medium transition-colors outline-none focus-visible:ring-2 focus-visible:ring-ring",
                      on
                        ? "border-ring bg-popover text-foreground dark:border-[#8E8E96] dark:bg-[#232327]"
                        : "border-border bg-card text-text-secondary hover:border-border-subtle hover:text-foreground",
                    )}
                  >
                    <FitGlyph fit={f.value} />
                    <span>{t(`displays.${f.key}`)}</span>
                  </button>
                );
              })}
            </div>
          </div>
        </div>
      )}

      {isAll && allHaveBrightness && (
        <div className="shrink-0 border-t border-border pt-2">
          <ValueSlider
            inline
            label={t("displays.brightness")}
            value={draft.brightness}
            disabled={count === 0}
            onChange={(v) => update({ brightness: v }, true)}
          />
        </div>
      )}
    </div>
  );

  return (
    <MasterDetail
      title={t("nav.displays")}
      loaded={loaded}
      rescanning={rescanning}
      onRescan={onRescan}
      allLabel={t("workspace.allDevices")}
      allCountText={t("displays.displayCount", { count: itemsCount })}
      items={listItems}
      selectedKey={selected}
      onSelect={onSelect}
      detailTitle={detailTitle}
      detailSubtitle={detailSubtitle}
      detailIcon={detailIcon}
      detailError={selectedItem?.device.status.state === "error" ? selectedItem.device.status.message : undefined}
      emptyState={<p className="py-12 text-center text-sm text-muted-foreground">{t("displays.empty")}</p>}
      tabs={[
        { value: "content", label: t("displays.content") },
        { value: "device", label: t("lighting.tabDevice") },
      ]}
      tab={displayTab}
      onTabChange={(v) => onDisplayTabChange(v === "device" ? "device" : "content")}
      tabsExtra={!isAll && displayTab === "content" ? modeSegmented : undefined}
      fillHeight={isCanvasActive}
      fullWidth={isCanvasActive}
      controls={controlsNode}
      infoSections={
        selectedItem ? (
          <>
            {selectedItem.info.has_brightness && <BrightnessSection item={selectedItem} />}
            <OrientationSection item={selectedItem} />
            <HardwareLayersSection item={selectedItem} />
            <DeviceSettingsSection device={selectedItem.device} />
            <HardwareInfoSection device={selectedItem.device} />
          </>
        ) : undefined
      }
    />
  );
}

function BrightnessSection({ item }: { item: DisplayItem }) {
  const { t } = useTranslation();
  const initialBrightness = item.status?.state.brightness ?? 80;
  const [val, setVal] = useSyncedDraft(initialBrightness);

  const commitBrightness = useDebouncedCallback((nextBrightness: number) => {
    const latestState = useAppStore.getState().devices.find((d) => d.info.id === item.device.info.id)?.displays?.[
      item.info.id
    ]?.state;
    const base = latestState ?? item.status?.state ?? { mode: { mode: "off" as const }, brightness: 80, rotation: 0 };
    void send(
      {
        cmd: "set_display",
        device: item.device.info.id,
        display: item.info.id,
        state: {
          mode: base.mode,
          brightness: nextBrightness,
          rotation: base.rotation,
        },
      },
      item.device.info.id,
    );
  }, 150);

  return (
    <InfoSection title={t("displays.brightness")}>
      <ValueSlider
        label={t("displays.brightness")}
        value={val}
        onChange={(v) => {
          setVal(v, { settle: true });
          commitBrightness(v);
        }}
      />
    </InfoSection>
  );
}

function OrientationSection({ item }: { item: DisplayItem }) {
  const { t } = useTranslation();
  const rotation = item.status?.state.rotation ?? 0;

  const setRotation = (nextRotation: number) => {
    const latestState = useAppStore.getState().devices.find((d) => d.info.id === item.device.info.id)?.displays?.[
      item.info.id
    ]?.state;
    const base = latestState ?? item.status?.state ?? { mode: { mode: "off" as const }, brightness: 80, rotation: 0 };
    void send(
      {
        cmd: "set_display",
        device: item.device.info.id,
        display: item.info.id,
        state: {
          mode: base.mode,
          brightness: base.brightness,
          rotation: nextRotation,
          ...(base.hardware_layers != null ? { hardware_layers: base.hardware_layers } : {}),
        },
      },
      item.device.info.id,
    );
  };

  return (
    <InfoSection title={t("displays.orientation")}>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <span className="flex items-center gap-1.5 text-xs text-text-secondary">
          <RotateCw className="size-3.5" />
          {t("displays.rotationAngle")}
        </span>
        <div className="max-w-full overflow-x-auto">
          <Segmented<number>
            ariaLabel={t("displays.rotationAngle")}
            value={rotation}
            onChange={setRotation}
            options={[0, 90, 180, 270].map((r) => ({ value: r, label: `${r}°` }))}
          />
        </div>
      </div>
      <p className="text-xs text-muted-foreground">{t("displays.orientationHint")}</p>
    </InfoSection>
  );
}

function HardwareLayersSection({ item }: { item: DisplayItem }) {
  const { t } = useTranslation();
  const layers = item.info.layers;
  if (!layers) return null;

  const defaultOn = layers.default_enabled ?? true;
  const enabled = item.status?.state.hardware_layers ?? defaultOn;

  const setEnabled = (next: boolean) => {
    const latestState = useAppStore.getState().devices.find((d) => d.info.id === item.device.info.id)?.displays?.[
      item.info.id
    ]?.state;
    const base = latestState ?? item.status?.state ?? { mode: { mode: "off" as const }, brightness: 80, rotation: 0 };
    void send(
      {
        cmd: "set_display",
        device: item.device.info.id,
        display: item.info.id,
        state: {
          mode: base.mode,
          brightness: base.brightness,
          rotation: base.rotation,
          hardware_layers: next,
        },
      },
      item.device.info.id,
    );
  };

  return (
    <InfoSection title={t("displays.hardwareLayers")}>
      <div className="flex items-center justify-between gap-3">
        <Label htmlFor={`hw-layers-${item.key}`} className="text-xs text-text-secondary">
          {t("displays.hardwareLayersLabel")}
        </Label>
        <Switch id={`hw-layers-${item.key}`} checked={enabled} onCheckedChange={setEnabled} />
      </div>
      <p className="text-xs text-muted-foreground">{t("displays.hardwareLayersHint")}</p>
    </InfoSection>
  );
}
