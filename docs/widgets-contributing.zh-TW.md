# 投稿小工具與螢幕設計到商店

([English](widgets-contributing.md))

zerorgb 商店透過已簽署的 `plugins-index` 發行通道提供社群製作的 HTML 小工具（`widgets/<id>/`）與螢幕設計（`designs/<id>/`）。投稿請透過 Pull Request 提交。

---

## 資料夾結構

### 小工具（`widgets/<id>/`）

- `widget.json`（**必填**）：`id`、`name`、`author`、`version`（語意化版本）、`license`、`default_size`（`{ "w": ..., "h": ... }`）、`min_size`、選填 `aspect`、`fps`、`tags`、`min_app_version`、`params[]`
- `widget.html`（**必填**）：MiniJinja 模板
- `style.css`（選填）：樣式表
- `assets/`（選填）：本機圖片（`PNG`/`JPEG`/`WebP`/`SVG`）與字型（`TTF`/`WOFF`/`WOFF2`）
- `preview.png`（選填，≤ 1 MB；未提供時 CI 會自動算繪產生）
- `README.md`（選填，建議附上說明與授權註記）

### 螢幕設計（`designs/<id>/`）

- `design.json`（**必填**）：`id`、`name`、`version`（語意化版本）、`author`、`license`、`targets`（如 `[{"width": 1920, "height": 480}, {"aspect": "wide"}]`）、`background_color`、選填 `background`，以及使用正規化 `0..1` 座標的 `widgets[]`
- `preview.png`（選填，≤ 1 MB；未提供時 CI 會自動算繪產生）

若螢幕設計使用了自訂 HTML 小工具，請在同一個 PR 中一併提供對應的 `widgets/<id>/`（或使用倉庫中已存在的小工具）。

---

## 如何提交 PR

1. Fork 專案並從 `main` 建立分支。
2. 在 `widgets/<id>/` 與／或 `designs/<id>/` 新增套件資料夾。
   - `<id>` 僅限英數字、`-` 與 `_`（1–80 字元），並與資料夾名稱一致。
   - 新套件請從 `"version": "1.0.0"` 開始；修改既有套件時必須遞增 `version`。
3. 在本機執行與 CI 相同的驗證器：
   ```powershell
   cargo run -p plugin-index -- validate --widgets widgets --designs designs
   ```
   或建置本機測試索引：
   ```powershell
   cargo run -p plugin-index -- build --plugins plugins --widgets widgets --designs designs --out target/test-index
   ```
4. 開啟 Pull Request。只要異動包含 `widgets/**` 或 `designs/**`，`plugins-index` 工作流程就會自動進行檢查。

---

## 審查檢查清單

提交前請逐項確認：

- [ ] **可編譯且可算繪：** 小工具在 `default_size` 與 `min_size` 皆能無錯誤算繪；螢幕設計在每個宣告的 target（尺寸與形狀）都能順利算繪。
- [ ] **自適應排版：** 小工具使用 `%`、flex 或 grid，調整大小後仍保持良好版面。
- [ ] **安全路徑與離線相容：** 不可出現 `..`、絕對路徑、`http://`、`https://`、`file://` 或超過 1 MB 的 `data:` URL。
- [ ] **禁止執行檔與腳本：** `.exe`、`.dll`、`.bat`、`.ps1`、`.sh`、`.js`、`.py` 等皆會被拒絕。
- [ ] **大小限制：** `preview.png` ≤ 1 MB（若有提供）；zip 壓縮檔與解壓總大小皆 ≤ 20 MB。
- [ ] **版本遞增：** 修改既有套件內容時必須調高 `version`。
- [ ] **標明授權：** `widget.json` / `design.json` 的 `license` 欄位不可空白。

---

## 授權與素材規範

- **僅接受寬鬆或開放內容授權：** 請在 `license` 使用 `CC0-1.0`、`MIT`、`Apache-2.0`、`CC-BY-4.0` 或相容的開放授權。
- **素材必須為原創或自由授權：** `assets/`（或背景圖片）中的所有圖片、圖示與字型必須為作者本人原創，或採用相容的自由授權（如 CC0、MIT、字型常用的 SIL OFL、或依 CC-BY 在 `README.md` 標註來源）。
- **禁止未授權第三方版權素材：** 請勿提交未經授權的品牌商標、商業專有字型、版權插畫或外部抓取之素材。
