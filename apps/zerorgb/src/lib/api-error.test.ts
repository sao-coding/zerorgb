/// <reference types="node" />
import fs from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import i18n, { APP_NS } from "@/lib/i18n";
import { apiErrorKey, formatAlert, formatApiError, formatApiErrorWithDetail, formatBrokerError } from "@/lib/api";
import en from "@/locales/en.json";
import zhCN from "@/locales/zh-CN.json";
import zhTW from "@/locales/zh-TW.json";

function collectRsFiles(dir: string, out: string[] = []): string[] {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "target" || entry.name === "node_modules") continue;
      collectRsFiles(full, out);
    } else if (entry.name.endsWith(".rs")) {
      out.push(full);
    }
  }
  return out;
}

function getByDottedKey(obj: Record<string, unknown>, dotted: string): unknown {
  return dotted.split(".").reduce<unknown>((acc, part) => {
    if (acc && typeof acc === "object" && part in acc) {
      return (acc as Record<string, unknown>)[part];
    }
    return null;
  }, obj);
}

describe("ApiError i18n", () => {
  it("contains every backend error key in en, zh-TW, and zh-CN locales", () => {
    const repoRoot = path.resolve(import.meta.dirname, "../../../..");
    const rsFiles = [
      ...collectRsFiles(path.join(repoRoot, "apps/zerorgb/src-tauri/src")),
      ...collectRsFiles(path.join(repoRoot, "crates")),
    ];

    const keyPattern = /"(errors\.[a-zA-Z0-9_.]+)"/g;
    const usedKeys = new Set<string>([
      "errors.code.not_found",
      "errors.code.invalid_argument",
      "errors.code.unsupported",
      "errors.code.permission_denied",
      "errors.code.internal",
    ]);

    for (const file of rsFiles) {
      const content = fs.readFileSync(file, "utf8");
      for (const match of content.matchAll(keyPattern)) {
        usedKeys.add(match[1]);
      }
    }

    expect(usedKeys.size).toBeGreaterThan(10);

    const locales: Record<string, Record<string, unknown>> = {
      en,
      "zh-TW": zhTW,
      "zh-CN": zhCN,
    };

    for (const key of usedKeys) {
      for (const [tag, bundle] of Object.entries(locales)) {
        const val = getByDottedKey(bundle, key);
        expect(typeof val, `missing ${key} in ${tag}`).toBe("string");
        expect((val as string).trim().length, `empty ${key} in ${tag}`).toBeGreaterThan(0);
      }
    }
  });

  it("formats ApiError using key, code fallback, and message fallback", () => {
    const tw = i18n.getFixedT("zh-TW", APP_NS);
    expect(
      formatApiError(
        {
          code: "not_found",
          message: "no such profile: p1",
          key: "errors.profile.notFound",
          params: { id: "p1" },
        },
        tw,
      ),
    ).toBe("找不到設定檔（p1）。");

    expect(
      formatApiError(
        {
          code: "permission_denied",
          message: "raw message",
          key: "errors.nonexistent.key",
        },
        tw,
      ),
    ).toBe("權限不足：raw message");

    expect(
      formatApiError(
        {
          code: "internal",
          message: "something failed",
        },
        tw,
      ),
    ).toBe("內部錯誤：something failed");
  });

  it("formats store, appUpdate, and media ApiErrors and extracts keys", () => {
    const enT = i18n.getFixedT("en", APP_NS);
    const storeErr = {
      code: "internal",
      message: "network: timeout",
      key: "errors.store.network",
      params: { detail: "network: timeout" },
    };
    expect(apiErrorKey(storeErr)).toBe("errors.store.network");
    expect(formatApiError(storeErr, enT)).toBe("Could not reach the plugin server (network: timeout).");

    const updateErr = {
      code: "unsupported",
      message: "portable copy",
      key: "errors.appUpdate.portable",
    };
    expect(apiErrorKey(updateErr)).toBe("errors.appUpdate.portable");
    expect(formatApiError(updateErr, enT)).toBe("Portable copies are never replaced in place.");

    const mediaErr = {
      code: "not_found",
      message: "media file not found: C:/missing.png",
      key: "errors.media.missing",
      params: { detail: "C:/missing.png" },
    };
    expect(apiErrorKey(mediaErr)).toBe("errors.media.missing");
    expect(formatApiError(mediaErr, enT)).toBe("Media file not found (C:/missing.png).");
    expect(apiErrorKey("plain")).toBeUndefined();
  });
});

describe("Runtime alert i18n", () => {
  it("contains every backend alerts.* key in en.json (parity across all 11 locales checked by i18n.test.ts)", () => {
    const repoRoot = path.resolve(import.meta.dirname, "../../../..");
    const rsFiles = [
      ...collectRsFiles(path.join(repoRoot, "apps/zerorgb/src-tauri/src")),
      ...collectRsFiles(path.join(repoRoot, "crates")),
    ];

    const keyPattern = /"(alerts\.[a-zA-Z0-9_]+(?:\.[a-zA-Z0-9_]+)+)"/g;
    const usedKeys = new Set<string>();

    for (const file of rsFiles) {
      const content = fs.readFileSync(file, "utf8");
      for (const match of content.matchAll(keyPattern)) {
        usedKeys.add(match[1]);
      }
    }

    expect(usedKeys.size).toBeGreaterThanOrEqual(20);

    for (const key of usedKeys) {
      const val = getByDottedKey(en, key);
      expect(typeof val, `missing ${key} in en.json`).toBe("string");
      expect((val as string).trim().length, `empty ${key} in en.json`).toBeGreaterThan(0);
    }
  });

  it("translates keyed alerts with params and falls back to raw message when unkeyed or unknown", () => {
    const tw = i18n.getFixedT("zh-TW", APP_NS);
    const rawMsg =
      "community.lianli-universal-screen: usb:PCIROOT(0)#PCI(0201)#PCI3-2 is in use by another program (permission denied: error 5)";

    const translated = formatAlert(
      {
        level: "warning",
        message: rawMsg,
        key: "alerts.device.inUseWindows",
        params: {
          plugin: "community.lianli-universal-screen",
          path: "usb:PCIROOT(0)#PCI(0201)#PCI3-2",
          error: "permission denied: error 5",
        },
      },
      tw,
    );
    expect(translated.text).toContain("community.lianli-universal-screen");
    expect(translated.text).not.toContain("PCIROOT");
    expect(translated.detail).toBe(rawMsg);

    // Unknown key falls back cleanly to raw English message with no redundant detail.
    expect(
      formatAlert(
        {
          level: "warning",
          message: "plugin warning from script",
          key: "alerts.unknown.futureKey",
        },
        tw,
      ),
    ).toEqual({ text: "plugin warning from script" });

    // Unkeyed alert falls back to raw message.
    expect(
      formatAlert(
        {
          level: "info",
          message: "Plugin custom message",
        },
        tw,
      ),
    ).toEqual({ text: "Plugin custom message" });

    // SMBus alert carries low-level error detail separately when not already in fallback message.
    const smbus = formatAlert(
      {
        level: "warning",
        message: "RAM RGB control via PawnIO requires administrator privileges",
        key: "alerts.smbus.adminRequired",
        params: { error: "open PawnIO: access denied" },
      },
      tw,
    );
    expect(smbus.text).toContain("PawnIO");
    expect(smbus.detail).toContain("open PawnIO: access denied");

    // ApiError detail helper includes raw message only when translation replaced it.
    const apiWithDetail = formatApiErrorWithDetail(
      {
        code: "not_found",
        message: "no such profile: p1",
        key: "errors.profile.notFound",
        params: { id: "p1" },
      },
      tw,
    );
    expect(apiWithDetail).toEqual({ text: "找不到設定檔（p1）。", detail: "no such profile: p1" });

    // Broker error translation & fallback.
    expect(
      formatBrokerError(
        {
          listening: false,
          lan: false,
          clients: [],
          error: "Port 1883 is already in use",
          error_key: "alerts.mqtt.brokerPortInUse",
          error_params: { port: "1883" },
        },
        tw,
      ),
    ).toContain("1883");
    expect(
      formatBrokerError(
        {
          listening: false,
          lan: false,
          clients: [],
          error: "raw broker error",
          error_key: "alerts.mqtt.nonexistent",
        },
        tw,
      ),
    ).toBe("raw broker error");
  });
});
