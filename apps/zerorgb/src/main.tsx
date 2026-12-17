import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { RouterProvider, createHashHistory, createRouter } from "@tanstack/react-router";
import "./styles/index.css";
import { routeTree } from "./routeTree.gen";
import { initRuntimeSync } from "./store/runtime-sync";
import { initI18n } from "./lib/i18n";
import { RegionPicker } from "./components/region-picker";
import { getCurrentWindow } from "@tauri-apps/api/window";

// Hash history: works for any frontendDist/custom-protocol build without server-side SPA fallback.
const router = createRouter({ routeTree, history: createHashHistory(), defaultPreload: "intent" });

declare module "@tanstack/react-router" {
  interface Register {
    router: typeof router;
  }
}

// The region picker overlay is a second window loading this same bundle.
const isPicker = getCurrentWindow().label === "region-picker";

if (!isPicker) initRuntimeSync();

// Language first (a local IPC round trip) so the first paint is already translated.
const root = document.querySelector("#root");
if (!root) throw new Error("missing #root element");

void initI18n().finally(() => {
  createRoot(root).render(
    <StrictMode>{isPicker ? <RegionPicker /> : <RouterProvider router={router} />}</StrictMode>,
  );
});
