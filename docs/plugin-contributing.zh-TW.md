# 貢獻裝置外掛

（[English](plugin-contributing.md)）

zerorgb 不接受硬體支援請求。每個裝置都由外掛驅動，外掛由一份 `plugin.toml` 設定檔和一個 [Luau](https://luau.org) 腳本組成。如果你的裝置還不支援，可以自己寫外掛。這份文件說明怎麼開始寫、發 Pull Request 需要什麼，以及外掛怎麼上架商店。技術細節請看 [docs/plugin-api.md](plugin-api.md)（英文）；燈效外掛（不是裝置）請看 [docs/effect-plugins.md](effect-plugins.md)。

---

## 兩種發布方式

| | 收進本 repo | 自行發布 |
|---|---|---|
| 位置 | 以 Pull Request 加到 `plugins/<dir>/` | 任何地方：你自己的 repo、zip 檔 |
| 商店 | 合併後自動上架 app 內的外掛商店 | 使用者自行複製到 `%APPDATA%\zerorgb\plugins\<id>` |
| 授權 | 需與 AGPL-3.0-or-later 相容 | 自由選擇 |
| 審核 | 有（見下方檢查清單） | 無 |

兩者用的是同一套外掛 API，可以先自行發布，之後再發 Pull Request。

---

## 開始寫外掛

1. 從 `examples/plugins/` 複製一個範例：
   - `zerorgb-demo-strip`：HID、裝置設定、兩個螢幕。
   - `zerorgb-demo-usb`：USB bulk、TX/RX companion 組合、硬體燈效。
   `plugins/` 裡的外掛都是實際測試過的驅動，涵蓋 HID、USB、Serial、I2C，也很適合參考。
2. 在 `plugin.toml` 填好 `id`（反向網域格式，例如 `community.vendor-model`）、`name`、`version = "0.1.0"`、`license`、`protocol_provenance`、`permissions` 和 `[[match]]` 規則（[設定檔說明](plugin-api.md#plugintoml)）。
3. 實作 `probe`、`init`，再依裝置功能實作：燈光用 `render`、螢幕用 `display`、風扇用 `set_fan` / `read_fans`、定期維護用 `tick`（[模組函式表](plugin-api.md#the-module-table)）。
4. 用 `plugin_run` 在不開 GUI 的情況下測試，先對虛擬裝置（fixture），再對實體裝置（[測試說明](plugin-api.md#testing-a-plugin)）：
   ```
   cargo run -p zerorgb-plugin-host --example plugin_run -- path/to/plugin --fixture fixture.json
   cargo run -p zerorgb-plugin-host --example plugin_run -- path/to/plugin --real --do "render:<zone>:#ff0000"
   ```
5. 要在 app 裡試用，把資料夾放到 `%APPDATA%\zerorgb\plugins\`（或設定 `ZERORGB_PLUGIN_DIRS`），再重新啟動 zerorgb。

---

## 裝置的特殊行為寫在外掛裡

核心不針對任何裝置。韌體時序、保持連線的指令、封包大小、緩衝區門檻這類細節都寫在外掛裡，善用 API 提供的裝置設定、`tick`、`keepalive_ms` 和螢幕能力宣告。如果外掛 API 真的無法表達裝置需要的東西，請開 issue 描述缺少的「通用」能力，不要把特定廠牌的行為寫進核心。只有外掛做不到，或修正本身確實是通用的，才會接受核心的修改。

---

## 如何發 Pull Request

1. Fork repo，從 `main` 開分支。
2. 把外掛放在 `plugins/<dir>/`：
   - `plugin.toml`、`main.luau`、`README.md`、`LICENSE`；參考了其他來源時加上 `NOTICE`。
   - 有設定項或具名區域時，加上 `locales/` 提供使用者看到的名稱。
   - `tests/` 放 golden 封包測試，加上 `tools/run_all.sh`（見下方）。
3. 執行 CI 會跑的檢查：
   ```
   bash tools/check-plugins.sh
   cargo run -p plugin-index -- build --plugins plugins --out target/test-index
   ```
4. 開 Pull Request。只要動到 `plugins/**`，`plugins-index` workflow 就會自動執行。

### Golden 封包測試

每個收錄的外掛都有：
- `tests/fixtures/`：虛擬裝置 `dev.json`，每個測試案例一個 `NAME.actions`，可選 `NAME.settings`。
- `tests/expected/NAME.txt`：`plugin_run` 印出的 IO 紀錄。
- `tools/run_all.sh`：有 `gen`（產生）和 `check`（比對）兩種模式。

可以直接照抄現有外掛的結構，例如 `plugins/asus-tuf-lc3-lcd/`。commit 之前請對照協定手動檢查產生的紀錄：它們是「外掛送出的內容正是裝置要的」的證明，不是產生完就好。

### 更新現有外掛

外掛的任何檔案有變動，就要調高 `plugin.toml` 的 `version`，版本不能倒退（CI 會檢查）。重新產生 golden 測試並檢查差異。

---

## 審核檢查清單

- [ ] **實機測試過**：在 Pull Request 註明裝置型號和韌體版本。
- [ ] **Golden 測試通過**：`bash tools/check-plugins.sh` 全綠，且預期紀錄有對照協定檢查過，不只是產生出來。
- [ ] **只做安全的寫入**：不送韌體更新、bootloader、清除 flash 等可能讓裝置變磚的指令，也不送不明的指令碼。
- [ ] **最小權限**：只要求實際用到的連線方式（`hid`、`usb`、`serial`、`i2c`）。
- [ ] **不為裝置特殊行為修改核心**：見上方說明。
- [ ] **有調高版本**：修改現有外掛時。
- [ ] **README**：支援的裝置（VID:PID）、能用的功能、未測試的部分、設定項。
- [ ] **授權與來源**：見下方。

---

## 授權與來源

- 收錄的外掛授權必須與 zerorgb 的 AGPL-3.0-or-later 相容（MIT、Apache-2.0、GPL-2.0-or-later、GPL-3.0、AGPL-3.0 等）。
- 在 `plugin.toml` 填寫 `protocol_provenance`，並在 README 說明協定知識從哪來：自己抓的 USB 封包、公開規格，或某個開源專案（寫出名稱並列在 `NOTICE`）。
- 不要從授權不相容的來源複製程式碼或封包紀錄。

詳見 [plugin-api.md → Licensing and provenance](plugin-api.md#licensing-and-provenance)。
