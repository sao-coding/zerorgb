import { notify } from "@/lib/notify";
import { refreshSavedColors } from "@/hooks/use-saved-colors";
import { refreshCatalog } from "@/lib/i18n";
import {
  daemonStatus,
  formatAlert,
  formatApiError,
  formatApiErrorWithDetail,
  getPlatformCapabilities,
  onDaemonDisconnected,
  onDaemonReady,
  onDaemonReconnected,
  onDaemonStarting,
  onEvent,
  onProfiles,
  profileActive,
  profileList,
  startupError,
} from "@/lib/api";
import { refreshDevices, refreshEffects, useAppStore } from "./app-store";

let started = false;

async function refreshProfiles() {
  try {
    const [profiles, active] = await Promise.all([profileList(), profileActive()]);
    useAppStore.getState().setProfiles(active, profiles);
  } catch {
    /* backend may not support profiles yet */
  }
}

function resync() {
  if (document.visibilityState === "visible") void refreshDevices();
}

function syncDaemonState() {
  startupError()
    .then((e) => useAppStore.setState({ startupError: e }))
    .catch((e) => {
      useAppStore.setState({ startupError: formatApiError(e) });
    });
  getPlatformCapabilities()
    .then((platform) => useAppStore.setState({ platform }))
    .catch(() => {});
  void refreshEffects();
  void refreshDevices();
  void refreshProfiles();
}

/** Fetch initial data and subscribe to runtime events. Call once at startup. */
export function initRuntimeSync(): void {
  if (started) return;
  started = true;

  syncDaemonState();

  onEvent((ev) => {
    const s = useAppStore.getState();
    switch (ev.event) {
      case "device_added":
      case "device_removed":
        void refreshDevices();
        break;
      case "state_changed":
        s.upsertDevice(ev.data);
        break;
      case "fan_telemetry":
        useAppStore.setState((st) => ({ telemetry: { ...st.telemetry, [ev.data.device]: ev.data.channels } }));
        break;
      case "alert": {
        const { text, detail } = formatAlert(ev.data);
        if (ev.data.level === "info") notify.info(text);
        else if (ev.data.level === "warning") notify.warning(text, { detail });
        else notify.error(text, { detail });
        break;
      }
    }
  })
    .then(() => {
      // Catch any device added while the event listener was registering.
      void refreshDevices();
    })
    .catch((e) => {
      const { text, detail } = formatApiErrorWithDetail(e);
      notify.error(text, { detail });
    });

  onProfiles((p) => useAppStore.getState().setProfiles(p.active, p.profiles)).catch(() => {});
  daemonStatus()
    .then((st) => useAppStore.setState({ daemonStarting: st.starting }))
    .catch(() => {});
  onDaemonStarting(() => {
    useAppStore.setState({ daemonStarting: true });
  }).catch(() => {});
  onDaemonReady(() => {
    useAppStore.setState({ daemonStarting: false });
    syncDaemonState();
    void refreshCatalog();
    void refreshSavedColors();
  }).catch(() => {});
  onDaemonDisconnected(() => {
    useAppStore.setState({ daemonDisconnected: true, daemonStarting: false });
  }).catch(() => {});
  onDaemonReconnected(() => {
    useAppStore.setState({ daemonDisconnected: false });
    daemonStatus()
      .then((st) => useAppStore.setState({ daemonStarting: st.starting }))
      .catch(() => {});
    syncDaemonState();
    void refreshCatalog();
    void refreshSavedColors();
  }).catch(() => {});

  window.addEventListener("focus", resync);
  document.addEventListener("visibilitychange", resync);
}

export { refreshProfiles };
