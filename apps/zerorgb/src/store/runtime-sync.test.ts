import { beforeEach, expect, it, vi } from "vitest";
import type { DaemonStatus, DeviceSnapshot, EffectDescriptor, PlatformCapabilities, ProfileMeta } from "@/types/api";

const mocks = vi.hoisted(() => ({
  disconnectHandlers: [] as (() => void)[],
  reconnectHandlers: [] as (() => void)[],
  startingHandlers: [] as (() => void)[],
  readyHandlers: [] as ((st: DaemonStatus) => void)[],
  daemonStatus: vi.fn<() => Promise<DaemonStatus>>(),
  fetchDevices: vi.fn<() => Promise<DeviceSnapshot[]>>(),
  fetchEffects: vi.fn<() => Promise<EffectDescriptor[]>>(),
  startupError: vi.fn<() => Promise<string | null>>(),
  getPlatformCapabilities: vi.fn<() => Promise<PlatformCapabilities>>(),
  profileList: vi.fn<() => Promise<ProfileMeta[]>>(),
  profileActive: vi.fn<() => Promise<string | null>>(),
  refreshCatalog: vi.fn<() => Promise<void>>(),
  refreshSavedColors: vi.fn<() => Promise<void>>(),
}));

vi.mock("@/lib/api", () => ({
  daemonStatus: mocks.daemonStatus,
  fetchDevices: mocks.fetchDevices,
  fetchEffects: mocks.fetchEffects,
  startupError: mocks.startupError,
  getPlatformCapabilities: mocks.getPlatformCapabilities,
  profileList: mocks.profileList,
  profileActive: mocks.profileActive,
  onEvent: vi.fn<() => Promise<() => void>>().mockResolvedValue(() => {}),
  onProfiles: vi.fn<() => Promise<() => void>>().mockResolvedValue(() => {}),
  onDaemonStarting: vi.fn<(cb: () => void) => Promise<() => void>>((cb) => {
    mocks.startingHandlers.push(cb);
    return Promise.resolve(() => {});
  }),
  onDaemonReady: vi.fn<(cb: (st: DaemonStatus) => void) => Promise<() => void>>((cb) => {
    mocks.readyHandlers.push(cb);
    return Promise.resolve(() => {});
  }),
  onDaemonDisconnected: vi.fn<(cb: () => void) => Promise<() => void>>((cb) => {
    mocks.disconnectHandlers.push(cb);
    return Promise.resolve(() => {});
  }),
  onDaemonReconnected: vi.fn<(cb: () => void) => Promise<() => void>>((cb) => {
    mocks.reconnectHandlers.push(cb);
    return Promise.resolve(() => {});
  }),
  formatAlert: vi.fn<(level: string, message: string) => string>((_l, m) => m),
  formatApiError: vi.fn<(e: unknown) => string>(() => "err"),
  formatApiErrorWithDetail: vi.fn<(e: unknown) => { text: string; detail?: string }>(() => ({ text: "err" })),
}));

vi.mock("@/lib/notify", () => ({ notify: { error: vi.fn<() => void>(), warning: vi.fn<() => void>() } }));
vi.mock("@/lib/i18n", () => ({ refreshCatalog: mocks.refreshCatalog }));
vi.mock("@/hooks/use-saved-colors", () => ({ refreshSavedColors: mocks.refreshSavedColors }));

beforeEach(() => {
  vi.clearAllMocks();
  vi.resetModules();
  mocks.disconnectHandlers.length = 0;
  mocks.reconnectHandlers.length = 0;
  mocks.startingHandlers.length = 0;
  mocks.readyHandlers.length = 0;
  mocks.daemonStatus.mockResolvedValue({ ready: true, starting: false, startup_error: null });
  mocks.fetchDevices.mockResolvedValue([]);
  mocks.fetchEffects.mockResolvedValue([]);
  mocks.startupError.mockResolvedValue(null);
  mocks.getPlatformCapabilities.mockResolvedValue({
    elevation: false,
    pawnio: false,
    foreground_helper: false,
    session_lock_watch: false,
  });
  mocks.profileList.mockResolvedValue([]);
  mocks.profileActive.mockResolvedValue(null);
  mocks.refreshCatalog.mockResolvedValue();
  mocks.refreshSavedColors.mockResolvedValue();
});

it("sets daemonDisconnected on disconnect and clears it with full state resync on reconnect", async () => {
  const { useAppStore } = await import("./app-store");
  const { initRuntimeSync } = await import("./runtime-sync");

  useAppStore.setState({
    daemonDisconnected: false,
    daemonStarting: false,
    devices: [],
    profiles: [],
    activeProfile: null,
  });
  initRuntimeSync();

  expect(mocks.disconnectHandlers).toHaveLength(1);
  expect(mocks.reconnectHandlers).toHaveLength(1);
  await vi.waitFor(() => {
    expect(mocks.fetchDevices).toHaveBeenCalledTimes(2);
    expect(mocks.profileList).toHaveBeenCalledTimes(1);
  });

  for (const cb of mocks.disconnectHandlers) cb();
  expect(useAppStore.getState().daemonDisconnected).toBe(true);

  const reconnectedDevice = { info: { id: "dev/1", name: "Reconnected" } } as unknown as DeviceSnapshot;
  const reconnectedProfile = { name: "Gaming", is_active: true } as unknown as ProfileMeta;
  mocks.fetchDevices.mockResolvedValueOnce([reconnectedDevice]);
  mocks.profileList.mockResolvedValueOnce([reconnectedProfile]);
  mocks.profileActive.mockResolvedValueOnce("Gaming");

  for (const cb of mocks.reconnectHandlers) cb();

  await vi.waitFor(() => {
    expect(useAppStore.getState().daemonDisconnected).toBe(false);
    expect(useAppStore.getState().devices).toHaveLength(1);
    expect(useAppStore.getState().activeProfile).toBe("Gaming");
  });

  expect(mocks.fetchDevices).toHaveBeenCalledTimes(3);
  expect(mocks.fetchEffects).toHaveBeenCalledTimes(2);
  expect(mocks.profileList).toHaveBeenCalledTimes(2);
  expect(mocks.profileActive).toHaveBeenCalledTimes(2);
  expect(mocks.startupError).toHaveBeenCalledTimes(2);
  expect(mocks.getPlatformCapabilities).toHaveBeenCalledTimes(2);
  expect(mocks.refreshCatalog).toHaveBeenCalledTimes(1);
  expect(mocks.refreshSavedColors).toHaveBeenCalledTimes(1);
});

it("tracks daemonStarting and resyncs when daemon-ready fires", async () => {
  mocks.daemonStatus.mockResolvedValueOnce({ ready: false, starting: true, startup_error: null });
  const { useAppStore } = await import("./app-store");
  const { initRuntimeSync } = await import("./runtime-sync");

  useAppStore.setState({ daemonStarting: false, devices: [] });
  initRuntimeSync();

  await vi.waitFor(() => {
    expect(useAppStore.getState().daemonStarting).toBe(true);
    expect(mocks.fetchDevices).toHaveBeenCalledTimes(2);
  });

  const readyDevice = { info: { id: "dev/2", name: "ReadyDevice" } } as unknown as DeviceSnapshot;
  mocks.fetchDevices.mockResolvedValueOnce([readyDevice]);
  for (const cb of mocks.readyHandlers) cb({ ready: true, starting: false, startup_error: null });

  await vi.waitFor(() => {
    expect(useAppStore.getState().daemonStarting).toBe(false);
    expect(useAppStore.getState().devices).toHaveLength(1);
  });

  expect(mocks.fetchDevices).toHaveBeenCalledTimes(3);
  expect(mocks.refreshCatalog).toHaveBeenCalledTimes(1);
  expect(mocks.refreshSavedColors).toHaveBeenCalledTimes(1);
});
