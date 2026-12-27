import { create } from "zustand";
import { notify } from "@/lib/notify";
import { execute, fetchDevices, fetchEffects, formatApiErrorWithDetail } from "@/lib/api";
import type {
  Command,
  DeviceSnapshot,
  EffectDescriptor,
  FanState,
  PlatformCapabilities,
  ProfileMeta,
} from "@/types/api";

export interface AppState {
  devices: DeviceSnapshot[];
  effects: EffectDescriptor[];
  /** Live fan telemetry, device id -> channel id -> state. */
  telemetry: Record<string, Record<string, FanState>>;
  startupError: string | null;
  daemonDisconnected: boolean;
  daemonStarting: boolean;
  platform: PlatformCapabilities;
  loaded: boolean;
  profiles: ProfileMeta[];
  activeProfile: string | null;
  /** Active UI language tag. */
  locale: string;
  /** Every selectable language (built-in + user + plugin files). */
  languages: { tag: string; name: string }[];

  setDevices: (d: DeviceSnapshot[]) => void;
  upsertDevice: (d: DeviceSnapshot) => void;
  setProfiles: (active: string | null, profiles: ProfileMeta[]) => void;
}

/** Number of changes that devices reported, and its value at the last one of each device. */
let changes = 0;
const changedAt = new Map<string, number>();

export const useAppStore = create<AppState>((set) => ({
  devices: [],
  effects: [],
  telemetry: {},
  startupError: null,
  daemonDisconnected: false,
  daemonStarting: false,
  platform: { elevation: false, pawnio: false, foreground_helper: false, session_lock_watch: false },
  loaded: false,
  profiles: [],
  activeProfile: null,
  locale: "en",
  languages: [],

  setDevices: (devices) => set({ devices, loaded: true }),
  upsertDevice: (d) => {
    changedAt.set(d.info.id, ++changes);
    set((s) =>
      s.devices.some((x) => x.info.id === d.info.id)
        ? { devices: s.devices.map((x) => (x.info.id === d.info.id ? d : x)) }
        : { devices: [...s.devices, d] },
    );
  },
  setProfiles: (activeProfile, profiles) => set({ activeProfile, profiles }),
}));

export const selectDevice = (id: string) => (s: AppState) => s.devices.find((d) => d.info.id === id);

/**
 * The device list from the backend. A device that reported a change while the list was on its way
 * stays as reported, because the list may be older.
 */
/**
 * `null` when a list asked for later arrived first: lists can arrive out of order, and an older one
 * would bring back a removed device or drop a new one.
 */
async function currentDevices(): Promise<DeviceSnapshot[] | null> {
  const asked = changes;
  const list = ++listsAsked;
  const devices = await fetchDevices();
  if (list < listShown) return null;
  listShown = list;
  const known = useAppStore.getState().devices;
  return devices.map((d) =>
    (changedAt.get(d.info.id) ?? 0) > asked ? (known.find((k) => k.info.id === d.info.id) ?? d) : d,
  );
}

/** Number of device lists asked for, and the number of the one shown last. */
let listsAsked = 0;
let listShown = 0;

export async function refreshDevices(): Promise<void> {
  try {
    const devices = await currentDevices();
    if (devices) useAppStore.getState().setDevices(devices);
  } catch {
    useAppStore.setState({ loaded: true });
  }
}

export async function refreshEffects(): Promise<void> {
  try {
    useAppStore.setState({ effects: await fetchEffects() });
  } catch {
    /* keep previous */
  }
}

/** Refetch one device (after a failed write) so the UI reverts to the real state. */
export async function refreshDevice(_id: string): Promise<void> {
  // The whole list: a fetched list counts as shown, so it must also be the one applied.
  await refreshDevices();
}

/** Run a command; on failure toast the error and resync the affected device(s). */
export async function send(cmd: Command, deviceId?: string): Promise<boolean> {
  try {
    await execute(cmd);
    return true;
  } catch (e) {
    const { text, detail } = formatApiErrorWithDetail(e);
    notify.error(text, { detail });
    await (deviceId ? refreshDevice(deviceId) : refreshDevices());
    return false;
  }
}
