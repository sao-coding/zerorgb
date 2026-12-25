import { beforeEach, expect, it, vi } from "vitest";
import type { DeviceSnapshot } from "@/types/api";

const fetchDevices = vi.hoisted(() => vi.fn<() => Promise<DeviceSnapshot[]>>());
vi.mock("@/lib/api", () => ({ fetchDevices }));
vi.mock("@/lib/notify", () => ({ notify: {} }));

import { refreshDevices, useAppStore } from "./app-store";

const device = (id: string, name: string) => ({ info: { id, name } }) as unknown as DeviceSnapshot;
const names = () => useAppStore.getState().devices.map((d) => d.info.name);

beforeEach(() => useAppStore.setState({ devices: [] }));

it("keeps a change that was reported while an older list was on its way", async () => {
  fetchDevices.mockImplementationOnce(() => {
    useAppStore.getState().upsertDevice(device("a", "a new"));
    return Promise.resolve([device("a", "a old"), device("b", "b")]);
  });
  await refreshDevices();
  expect(names()).toEqual(["a new", "b"]);
});

it("takes over a list that was requested after the last change", async () => {
  useAppStore.getState().upsertDevice(device("a", "a old"));
  fetchDevices.mockResolvedValueOnce([device("a", "a new")]);
  await refreshDevices();
  expect(names()).toEqual(["a new"]);
});
