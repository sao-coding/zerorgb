/// <reference types="node" />
import fs from "node:fs";
import path from "node:path";
import { beforeEach, describe, expect, it, vi } from "vitest";

const invokeMock = vi.fn<(cmd: string, args?: unknown) => Promise<unknown>>();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: unknown) => (args === undefined ? invokeMock(cmd) : invokeMock(cmd, args)),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn<() => Promise<() => void>>().mockResolvedValue(() => {}),
}));

import * as api from "@/lib/api";
import * as htmlWidgets from "@/lib/html-widgets";
import { initI18n, refreshCatalog, setLanguage } from "@/lib/i18n";
import { listDesignTemplates, presetTemplates } from "@/lib/design-templates";

describe("daemon_call wrapper param mapping", () => {
  beforeEach(() => {
    invokeMock.mockReset();
    invokeMock.mockResolvedValue(null);
  });

  it("maps camelCase JS args to snake_case RPC params in api.ts", async () => {
    await api.displayPreview("dev1", "lcd", "assets/a.png", "cover", 90, undefined, 256);
    expect(invokeMock).toHaveBeenLastCalledWith("daemon_call", {
      method: "display_preview",
      params: {
        device: "dev1",
        display: "lcd",
        path: "assets/a.png",
        fit: "cover",
        rotation: 90,
        mode: null,
        max_edge: 256,
      },
    });

    await api.duplicateCanvas("c1", "c2", "Copy", 12345);
    expect(invokeMock).toHaveBeenLastCalledWith("daemon_call", {
      method: "duplicate_canvas",
      params: {
        id: "c1",
        new_id: "c2",
        new_name: "Copy",
        updated_at: 12345,
      },
    });

    await api.exportCanvasZip("c1", "/tmp/c1.zip");
    expect(invokeMock).toHaveBeenLastCalledWith("daemon_call", {
      method: "export_canvas_zip",
      params: { id: "c1", zip_path: "/tmp/c1.zip" },
    });

    const sampleDesign = {
      id: "c1",
      name: "Canvas",
      width: 100,
      height: 100,
      round: false,
      background_color: "#000000",
      layers: [],
      updated_at: 1,
    };
    await api.exportCanvasDataZip(sampleDesign, "/tmp/data.zip");
    expect(invokeMock).toHaveBeenLastCalledWith("daemon_call", {
      method: "export_canvas_data_zip",
      params: { design: sampleDesign, zip_path: "/tmp/data.zip" },
    });

    await api.exportDesignTemplateZip("d1", "/tmp/d1.zip");
    expect(invokeMock).toHaveBeenLastCalledWith("daemon_call", {
      method: "export_design_template_zip",
      params: { id: "d1", zip_path: "/tmp/d1.zip" },
    });

    await api.importDesignZip("/tmp/in.zip");
    expect(invokeMock).toHaveBeenLastCalledWith("daemon_call", {
      method: "import_design_zip",
      params: { zip_path: "/tmp/in.zip" },
    });

    await api.importPackageZip("/tmp/pkg.zip");
    expect(invokeMock).toHaveBeenLastCalledWith("daemon_call", {
      method: "import_package_zip",
      params: { zip_path: "/tmp/pkg.zip" },
    });

    await api.previewDesignThumbnail({
      width: 240,
      height: 240,
      round: true,
      backgroundColor: "#112233",
      layers: [],
      maxEdge: 120,
    });
    expect(invokeMock).toHaveBeenLastCalledWith("daemon_call", {
      method: "preview_design_thumbnail",
      params: {
        width: 240,
        height: 240,
        round: true,
        background_color: "#112233",
        background: null,
        layers: [],
        max_edge: 120,
      },
    });
  });

  it("maps html-widgets.ts wrappers to snake_case daemon_call params", async () => {
    await htmlWidgets.createHtmlWidget("w1", "Widget", "ring");
    expect(invokeMock).toHaveBeenLastCalledWith("daemon_call", {
      method: "create_html_widget",
      params: { id: "w1", name: "Widget", example_id: "ring" },
    });

    await htmlWidgets.importHtmlWidget("/tmp/w.zip");
    expect(invokeMock).toHaveBeenLastCalledWith("daemon_call", {
      method: "import_html_widget",
      params: { zip_path: "/tmp/w.zip" },
    });

    await htmlWidgets.exportHtmlWidget("w1", "/tmp/out.zip");
    expect(invokeMock).toHaveBeenLastCalledWith("daemon_call", {
      method: "export_html_widget",
      params: { id: "w1", zip_path: "/tmp/out.zip" },
    });

    await htmlWidgets.previewHtml({
      widgetId: "w1",
      width: 200,
      height: 200,
      round: false,
      timeMs: 500,
    });
    expect(invokeMock).toHaveBeenLastCalledWith("daemon_call", {
      method: "preview_html",
      params: {
        widget_id: "w1",
        html: null,
        css: null,
        manifest: null,
        params: null,
        width: 200,
        height: 200,
        round: false,
        time_ms: 500,
      },
    });
  });

  it("routes i18n.ts through daemon_call", async () => {
    invokeMock
      .mockResolvedValueOnce({ languages: [], app_user: {}, plugins: {} })
      .mockResolvedValueOnce("zh-TW")
      .mockResolvedValueOnce(null);

    await initI18n();
    expect(invokeMock).toHaveBeenNthCalledWith(1, "daemon_call", { method: "i18n_catalog", params: {} });
    expect(invokeMock).toHaveBeenNthCalledWith(2, "daemon_call", { method: "i18n_get_locale", params: {} });
    expect(invokeMock).toHaveBeenNthCalledWith(3, "daemon_call", {
      method: "i18n_apply_tray",
      params: { tag: "zh-TW" },
    });

    invokeMock.mockResolvedValueOnce({ languages: [], app_user: {}, plugins: {} });
    await refreshCatalog();
    expect(invokeMock).toHaveBeenLastCalledWith("daemon_call", { method: "i18n_catalog", params: {} });

    await setLanguage("en");
    expect(invokeMock).toHaveBeenLastCalledWith("daemon_call", {
      method: "i18n_set_locale",
      params: { tag: "en" },
    });
  });

  it("routes design-templates.ts through daemon_call", async () => {
    invokeMock.mockResolvedValueOnce([]);
    const templates = await listDesignTemplates();
    expect(templates).toEqual(presetTemplates());
    expect(invokeMock).toHaveBeenLastCalledWith("daemon_call", {
      method: "list_design_templates",
      params: {},
    });
  });

  it("keeps desktop-only commands as direct Tauri invokes", async () => {
    await api.openConfigDir();
    expect(invokeMock).toHaveBeenLastCalledWith("open_config_dir");

    await api.openLogDir();
    expect(invokeMock).toHaveBeenLastCalledWith("open_log_dir");

    await api.getPlatformCapabilities();
    expect(invokeMock).toHaveBeenLastCalledWith("get_platform_capabilities");

    await api.appUpdateInfo();
    expect(invokeMock).toHaveBeenLastCalledWith("app_update_info");

    await api.appUpdateInstall();
    expect(invokeMock).toHaveBeenLastCalledWith("app_update_install");

    await api.appUpdateSkip("0.4.0");
    expect(invokeMock).toHaveBeenLastCalledWith("app_update_skip", { version: "0.4.0" });

    await api.getAdminAutostartStatus();
    expect(invokeMock).toHaveBeenLastCalledWith("get_admin_autostart_status");

    await api.setRunAsAdmin(true);
    expect(invokeMock).toHaveBeenLastCalledWith("set_run_as_admin", { enabled: true });

    await api.setAutostart(true);
    expect(invokeMock).toHaveBeenLastCalledWith("set_autostart", { enabled: true });

    await api.relaunchAsAdmin();
    expect(invokeMock).toHaveBeenLastCalledWith("relaunch_as_admin");

    await api.installPawnio();
    expect(invokeMock).toHaveBeenLastCalledWith("install_pawnio");

    await api.quitDaemon();
    expect(invokeMock).toHaveBeenLastCalledWith("quit_daemon");
  });

  it("every daemon_call method in frontend wrappers is registered in zerorgb-service rpc.rs", () => {
    const repoRoot = path.resolve(import.meta.dirname, "../../../..");
    const rpcSrc = fs.readFileSync(path.join(repoRoot, "crates/zerorgb-service/src/rpc.rs"), "utf8");
    const wrapperFiles = ["api.ts", "html-widgets.ts", "i18n.ts", "design-templates.ts"];

    const calledMethods = new Set<string>();
    for (const file of wrapperFiles) {
      const content = fs.readFileSync(path.join(repoRoot, "apps/zerorgb/src/lib", file), "utf8");
      for (const m of content.matchAll(/daemonCall(?:<[^>]+>)?\(\s*"([a-z0-9_]+)"/g)) {
        calledMethods.add(m[1]);
      }
      for (const m of content.matchAll(/invoke(?:<[^>]+>)?\(\s*"daemon_call"\s*,\s*\{\s*method:\s*"([a-z0-9_]+)"/g)) {
        calledMethods.add(m[1]);
      }
    }

    expect(calledMethods.size).toBeGreaterThan(60);
    for (const method of calledMethods) {
      expect(rpcSrc, `RPC method ${method} missing from rpc.rs`).toContain(`"${method}"`);
    }
  });
});
