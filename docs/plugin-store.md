# Plugin store and app updates

The plugins page of the app has three tabs: **Installed**, **Store** and **Updates**. The store
lists plugins from a signed index published by CI, installs them into
`%APPDATA%\zerorgb\plugins\<id>` and recommends plugins for devices that are plugged in but have
no plugin. The same release flow also publishes signed **app updates**.

Two independent key pairs protect two independent things. Both are generated once by the owner
and both private keys live only in GitHub secrets:

| | what it signs | tool | public key goes to | secrets |
|---|---|---|---|---|
| **index key** (minisign, Ed25519) | `index.json` (which names every package by sha256) | `plugin-index keygen` | `INDEX_PUBKEY` in `crates/zerorgb-store/src/lib.rs` | `ZERORGB_INDEX_SIGNING_KEY`, `ZERORGB_INDEX_SIGNING_KEY_PASSWORD` |
| **updater key** (Tauri, minisign format) | the NSIS installer of an app release | `npx tauri signer generate` | `plugins.updater.pubkey` in `apps/zerorgb/src-tauri/tauri.conf.json` | `TAURI_SIGNING_PRIVATE_KEY`, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` |

Both public keys are set in the repository. If one is ever reset to a placeholder, the store and
the updater report "not configured" in the UI instead of failing, and CI refuses to publish an
index the app could not verify.

## What the owner must set up

1. **Index key pair** (once, on a trusted machine, never inside the repository):
   ```sh
   cargo build --release -p plugin-index
   ZERORGB_INDEX_SIGNING_KEY_PASSWORD='choose-a-password' \
     target/release/plugin-index keygen --out ~/zerorgb-keys
   ```
   It prints the base64 public key. Put it into `INDEX_PUBKEY`
   (`crates/zerorgb-store/src/lib.rs`), commit. Store the **content** of
   `zerorgb-keys/zerorgb-index.key` as the repository secret `ZERORGB_INDEX_SIGNING_KEY` and the
   password as `ZERORGB_INDEX_SIGNING_KEY_PASSWORD`. Keep an offline backup of the key file.
   (`minisign -G` of minisign 0.12 and older also produces a compatible Ed25519 key; newer
   minisign defaults to SLH-DSA, which the app does not verify.)
2. **Updater key pair**: `npx tauri signer generate -w ~/zerorgb-updater.key` (from
   `apps/zerorgb`). Put the printed public key into `plugins.updater.pubkey` of
   `tauri.conf.json`, the private key file content into the secret `TAURI_SIGNING_PRIVATE_KEY` and
   its password into `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. Losing this key means installed apps can
   never be updated in place again: back it up.
3. Merge to `main`. The `plugins-index` workflow runs (it triggers on changes under `plugins/**`;
   use "Run workflow" for the first publish) and creates the rolling release `plugins-index`.
   Check that `https://github.com/sao-coding/zerorgb/releases/download/plugins-index/index.json`
   and `index.json.minisig` exist.
4. Release as usual (tag, `release` workflow). The build job needs the two updater secrets and the
   release gets `*-setup.exe.sig` and `latest.json` assets.
5. Optional: protect the `plugins-index` tag / release from deletion.

## Index format

`index.json` (schema 1) next to `index.json.minisig` (a normal minisign signature of the exact
bytes of `index.json`) and one zip per plugin, all assets of the release `plugins-index`:

```json
{
  "schema": 1,
  "generated_at": "2026-12-13T12:00:00Z",
  "plugins": [
    {
      "id": "community.royuan-keyboard",
      "name": "Royuan keyboard (legacy profile + PK02 per-key)",
      "names": { "en": "...", "zh-TW": "..." },
      "version": "0.2.1",
      "api": "1",
      "license": "AGPL-3.0-or-later",
      "permissions": ["hid"],
      "match": [ { "vid": 12625, "pid": 16400, "transport": "hid", "interface": 2 } ],
      "description": { "en": "...", "zh-TW": "..." },
      "min_app_version": "0.1.0",
      "url": "https://github.com/sao-coding/zerorgb/releases/download/plugins-index/community.royuan-keyboard-0.2.1.zip",
      "sha256": "<hex sha256 of the zip>",
      "size": 36209,
      "content_hash": "<hex sha256 of the file list>"
    }
  ]
}
```

* `id`, `name`, `version`, `api`, `license`, `permissions`, `match[]` are copied from
  `plugin.toml` (`match[]` keeps every `[[match]]` key: `vid`, `pid` (number or `"*"`),
  `transport`, `usage_page`, `usage`, `interface`, `subsys_vid`, `subsys_pid`, `port`, `address`,
  `display_name`).
* `names` / `description` come from `locales/<locale>.json` (`plugin.name`, `plugin.description`)
  when present.
* `min_app_version`: optional key of `plugin.toml`; default is the workspace version that built the
  index. The app does not offer (or install) a plugin whose `min_app_version` is newer than itself
  or whose `api` it does not speak.
* `content_hash` is a hash over the sorted `(path, size, sha256)` list of the package files. It
  does not depend on the zip encoder and is what the version-bump rule compares.

### Packages

`<id>-<version>.zip` holds every file of `plugins/<dir>/` except the top-level `tests/` and
`tools/` folders and hidden files. The zip is deterministic: entries sorted by path, fixed
modification time (2020-01-01), fixed permissions, deflate. Building twice gives identical bytes
(unit-tested). Symlinks in a plugin folder fail the build.

### Version rule

A plugin whose files changed must change its `version`; versions never go backwards. CI compares
the new index with the previously published one (`plugin-index check`) and fails the workflow
(also on pull requests) otherwise. A plugin that is new in the index is always fine.

## CI

`.github/workflows/plugins-index.yml`

* pull requests that touch `plugins/**`: golden packet tests (`tools/check-plugins.sh`), build the
  packages and the index, version rule. Nothing is published.
* push to `main` (same paths) and manual runs: additionally sign (`plugin-index sign`, secrets
  above), verify the signature with the key embedded in the app (`plugin-index verify`, fails
  if `INDEX_PUBKEY` does not match the signing key), and upload to the rolling release
  `plugins-index` (`gh release upload --clobber`): zips first, then `index.json` and
  `index.json.minisig`; zips of old versions are deleted. The release is created as a prerelease
  with `--latest=false` so it never becomes `releases/latest` (the app updater reads
  `releases/latest/download/latest.json`).

Tool: `tools/plugin-index` (`build`, `check`, `sign`, `verify`, `keygen`; `--help` on each).

## Client

Crate `crates/zerorgb-store`; UI commands in `docs/api.md`.

* **Index**: downloads `index.json` and `index.json.minisig` (index at most 4 MiB), verifies the
  signature with the embedded key and rejects unsigned or wrongly signed indexes, then caches both
  in `%APPDATA%\zerorgb\store\`. The cache is verified again every time it is read. Offline, the
  cache is used and the UI says so.
* **Install**: refuses entries the app cannot run (`min_app_version`, `api`). Downloads the zip (at
  most `size` bytes), checks size and sha256 against the signed index, extracts into
  `%APPDATA%\zerorgb\store\tmp\<id>-<unique>` rejecting absolute paths, `..`, backslashes, drive
  letters, symlinks, more than 2000 files or 64 MiB, validates that `plugin.toml` has the entry's
  `id` and `version` and a supported `api`, then replaces `%APPDATA%\zerorgb\plugins\<id>` with
  two renames (the old copy is restored if the second fails). The runtime then reloads plugins, so
  the devices appear without a restart. The install is recorded in
  `%APPDATA%\zerorgb\store\installed.json` (`id`, `version`, `source = "store"`, `installed_at`).
* **Uninstall** removes only `%APPDATA%\zerorgb\plugins\<id>` of a store-installed plugin.
  Bundled plugins (next to the executable) cannot be removed, only overridden: a store version
  in AppData wins over the bundled one of the same id (later plugin dirs override earlier ones).
  Uninstalling the store copy brings the bundled one back.
* **Recommendations**: the runtime keeps the endpoints (USB, HID, I2C) the last device scan saw. An
  entry is recommended when one of its `match[]` rules accepts such an endpoint (same semantics as
  the plugin host: `vid`, `pid` / `"*"`, `usage_page`, `usage`, `interface`, I2C subsystem ids) and
  the plugin is not installed or is installed but does not load. Several interfaces of one
  device count once. **Nothing is ever installed automatically.**
* **Updates**: an installed plugin with a lower version than the (compatible) index entry. A store
  version also counts as an update for a bundled plugin of the same id.
* **Settings** (`store/settings.json`): "Check for plugin updates on startup" (default on, 8 s
  after start, refreshes the cache and shows a toast), "Index URL" (advanced; default above; the
  index must still be signed by the embedded key), "Check for updates on startup" for the app.

Files: `%APPDATA%\zerorgb\store\{index.json, index.json.minisig, installed.json, settings.json,
tmp\}`.

## App updates

Official `tauri-plugin-updater` v2, endpoint
`https://github.com/sao-coding/zerorgb/releases/latest/download/latest.json`, signed artifacts
(`bundle.createUpdaterArtifacts = true`).

* **Release workflow**: the build job signs with `TAURI_SIGNING_PRIVATE_KEY` (+ `_PASSWORD`), stages
  `zerorgb-<ver>-windows-x64-setup.exe.sig`, and the publish job writes `latest.json` in Tauri's
  static format (`version`, `notes` = the release notes, `pub_date`, and `signature` and `url` for
  `platforms.windows-x86_64`, `linux-x86_64` and each package: `-nsis`, `-appimage`, `-deb`, `-rpm`)
  and uploads it with the other assets. `scripts/ci/build-linux.sh` signs the Linux packages.
  Prereleases are never offered (`releases/latest` skips them). Normal local builds
  (`npx tauri build --no-bundle`) do not need the key.
* **Installed (NSIS) build**: Settings → About → "App updates": version, "Check now", automatic
  check on startup (default on), release notes, "Download" with progress, then "Install and
  restart". Before the installer starts, the app stops the background service, so plugins
  restore their device state. The installer updates the copy it was started from, for
  one user or for all users (`nsis-hooks.nsh`), and restarts the app without administrator rights,
  which starts the service again. Accounts with administrator rights get a UAC prompt. If starting the
  installer fails the app restarts itself.
* **Linux packages**: update like the NSIS build. deb and rpm ask for the administrator password, the
  AppImage replaces its own file. The app then restarts itself. Any other copy counts as portable.
* **Portable build** (Windows): detected by **no `uninstall.exe` next to the executable** (the NSIS installer
  always puts one into the install folder; the portable zip never contains it). Portable copies
  only show "new version available" with the notes and a link to the release page; they are never
  replaced in place and the download / install commands refuse.
* **Not configured**: while `plugins.updater.pubkey` is still `REPLACE_WITH_TAURI_UPDATER_PUBKEY`
  the card shows "Updates are not configured in this build" and no request is made.

## Local testing

* Unit tests: `cargo test -p zerorgb-store -p plugin-index` (throwaway keys are generated inside
  the tests; nothing is written outside temp directories, no network).
* Try the whole chain by hand with a throwaway key:
  ```sh
  ZERORGB_INDEX_SIGNING_KEY_PASSWORD=pw plugin-index keygen --out /tmp/k
  plugin-index build --out /tmp/idx --base-url http://127.0.0.1:8000
  ZERORGB_INDEX_SIGNING_KEY="$(cat /tmp/k/zerorgb-index.key)" ZERORGB_INDEX_SIGNING_KEY_PASSWORD=pw \
    plugin-index sign --index /tmp/idx/index.json
  plugin-index verify --index /tmp/idx/index.json --pubkey "$(tail -1 /tmp/k/zerorgb-index.pub)"
  ```
  To use it in an app build, temporarily set `INDEX_PUBKEY` to that public key, serve `/tmp/idx`
  (for example `python -m http.server`) and set the "Index URL" in the store settings. Never commit
  such a key.
