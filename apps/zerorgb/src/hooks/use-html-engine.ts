import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { errorMessage } from "@/lib/api";
import {
  htmlEngineDownload,
  htmlEngineStatus,
  onHtmlEngineProgress,
  type HtmlEngineProgress,
  type HtmlEngineStatus,
} from "@/lib/html-widgets";
import { notify } from "@/lib/notify";

export function useHtmlEngine(onInstalled?: () => void) {
  const { t } = useTranslation();
  const [status, setStatus] = useState<HtmlEngineStatus | null>(null);
  const [downloading, setDownloading] = useState(false);
  const [progress, setProgress] = useState<HtmlEngineProgress | null>(null);

  const refresh = useCallback(async () => {
    try {
      const s = await htmlEngineStatus();
      setStatus(s);
      return s;
    } catch {
      return null;
    }
  }, []);

  useEffect(() => {
    let active = true;
    void htmlEngineStatus()
      .then((s) => {
        if (active) setStatus(s);
      })
      .catch(() => {});
    const unlisten = onHtmlEngineProgress((p) => {
      if (active) setProgress(p);
    });
    return () => {
      active = false;
      void unlisten.then((f) => f());
    };
  }, []);

  const download = useCallback(async () => {
    setDownloading(true);
    setProgress(null);
    try {
      const next = await htmlEngineDownload();
      setStatus(next);
      notify.success(t("displays.html.engineInstalled"));
      onInstalled?.();
      return next;
    } catch (e) {
      notify.error(errorMessage(e));
      return null;
    } finally {
      setDownloading(false);
    }
  }, [onInstalled, t]);

  return { status, downloading, progress, refresh, download };
}
