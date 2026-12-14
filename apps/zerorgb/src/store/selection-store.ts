import { useEffect } from "react";
import { create } from "zustand";
import { useAppStore } from "@/store/app-store";

export type WorkspaceKey = "lighting" | "fans" | "displays";
// oxlint-disable-next-line typescript/ban-types -- `string & {}` keeps "all" in editor completion
export type SelectionValue = "all" | (string & {});

export type DetailTab = "lighting" | "device";

interface SelectionState {
  /** Last detail tab of the lighting workspace (kept for the session). */
  lightingTab: DetailTab;
  setLightingTab: (tab: DetailTab) => void;
  lighting: string;
  fans: string;
  displays: string;
  set: (ws: WorkspaceKey, value: string) => void;
  reconcile: (ws: WorkspaceKey, validIds: string[], loaded: boolean) => void;
}

export const useSelectionStore = create<SelectionState>((set) => ({
  lightingTab: "lighting",
  setLightingTab: (lightingTab) => set({ lightingTab }),
  lighting: "all",
  fans: "all",
  displays: "all",

  set: (ws, value) => set({ [ws]: value || "all" }),

  reconcile: (ws, validIds, loaded) =>
    set((s) => {
      if (!loaded) return s;
      const cur = s[ws];
      if (cur === "all" || validIds.includes(cur)) return s;
      return { [ws]: "all" };
    }),
}));

/**
 * Bind a workspace's single-selection state (`"all" | <key>`):
 * defaults to `"all"`, preserves selection across route transitions,
 * and falls back to `"all"` if the selected item disappears.
 */
export function useWorkspaceSelection(ws: WorkspaceKey, validIds: string[]) {
  const loaded = useAppStore((s) => s.loaded);
  const stored = useSelectionStore((s) => s[ws]);
  const set = useSelectionStore((s) => s.set);
  const reconcile = useSelectionStore((s) => s.reconcile);

  const key = validIds.join("\0");
  useEffect(() => {
    // Rebuilt from `key` so the effect reruns only when the id list really changes.
    reconcile(ws, key ? key.split("\0") : [], loaded);
  }, [ws, key, loaded, reconcile]);

  const selected = loaded && stored !== "all" && !validIds.includes(stored) ? "all" : stored;

  return {
    selected,
    set: (value: string) => set(ws, value),
  };
}
