import { useEffect, useState } from "react";
import { displayPreview } from "@/lib/api";
import type { DisplayMode } from "@/types/api";

/** Refresh period for live previews (sensor values and the clock move). */
const REFRESH_MS = 1500;

/**
 * Real frame of a gauge / panel as the runtime draws it (current sensor readings, example values
 * when a sensor has none). Re-renders shortly after `mode` changes and then every ~1.5 s.
 * Returns `undefined` while loading, for other modes or when the preview is unavailable.
 */
export function useLivePreview(
  target: { device: string; display: string } | undefined,
  mode: DisplayMode | undefined,
  rotation: number,
): string | undefined {
  // The frame is tagged with the request it belongs to, so a stale one is never shown.
  const [frame, setFrame] = useState<{ key: string; url: string | undefined }>();
  const live = mode?.mode === "gauge" || mode?.mode === "panel" || mode?.mode === "canvas" || mode?.mode === "html";
  const modeKey = live ? JSON.stringify(mode) : "";
  const device = target?.device;
  const display = target?.display;
  const requestKey = live && device && display ? `${device}\0${display}\0${rotation}\0${modeKey}` : "";

  useEffect(() => {
    if (!modeKey || !device || !display) return;
    const liveMode = JSON.parse(modeKey) as DisplayMode;
    const key = `${device}\0${display}\0${rotation}\0${modeKey}`;
    const setUrl = (url: string | undefined) => setFrame({ key, url });
    let dead = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const run = () => {
      displayPreview(device, display, "", "cover", rotation, liveMode)
        .then((u) => {
          if (!dead) setUrl(u);
        })
        .catch(() => {
          if (!dead) setUrl(undefined);
        })
        .finally(() => {
          if (!dead) timer = setTimeout(run, REFRESH_MS);
        });
    };
    timer = setTimeout(run, 120);
    return () => {
      dead = true;
      clearTimeout(timer);
    };
  }, [device, display, rotation, modeKey]);

  return requestKey && frame?.key === requestKey ? frame.url : undefined;
}
