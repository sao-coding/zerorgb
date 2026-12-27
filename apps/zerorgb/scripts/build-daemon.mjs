// Builds the desktop `zerorgb` (background service, tray and CLI) that the installers put next to
// the app, and copies it to target/desktop/. Runs before every `tauri build`. The copy has a fixed
// place for tauri.linux.conf.json and nsis-hooks.nsh, and a later `cargo build -p zerorgb-cli`
// with other features cannot replace it.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "../../..");
const debug = process.env.TAURI_ENV_DEBUG === "true";
const exe = process.platform === "win32" ? "zerorgb.exe" : "zerorgb";

const build = ["build", "-p", "zerorgb-cli", "--features", "desktop"];
if (!debug) build.push("--release");
if (process.env.CI) build.push("--locked");
execFileSync("cargo", build, { cwd: root, stdio: "inherit" });

const metadata = /** @type {{ target_directory: string }} */ (
  JSON.parse(
    execFileSync("cargo", ["metadata", "--no-deps", "--format-version", "1"], {
      cwd: root,
      encoding: "utf8",
      maxBuffer: 64 * 1024 * 1024,
    }),
  )
);
const built = join(metadata.target_directory, debug ? "debug" : "release", exe);
const staged = join(root, "target", "desktop", exe);
mkdirSync(dirname(staged), { recursive: true });
copyFileSync(built, staged);
