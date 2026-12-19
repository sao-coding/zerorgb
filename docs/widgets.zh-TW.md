# LCD 螢幕 HTML/CSS 小工具與螢幕設計指南

zerorgb 支援在 **螢幕設計（Design）** 中混合背景圖片、內建小工具與 **HTML + CSS 小工具**，並透過 **MiniJinja** 模板語法（例如 `{{ cpu.temp.value | fixed(0) }}℃`）顯示即時系統數值。

> [!IMPORTANT]
> HTML 小工具由 **Takumi** 在 CPU 上依小工具自身尺寸算繪並合成到螢幕，**不使用瀏覽器 / WebView**，也**不執行 JavaScript**。

---

## 快速開始

1. 在 zerorgb 開啟 **顯示器**，選擇螢幕並將內容切換為 **設計（Design）**。
2. 開啟 **範本** 套用內建螢幕設計（`wide-dashboard`、`square-stats`、`round-ring` 等），或在商店（**外掛** 頁面 → **小工具**／**螢幕設計** 分頁）安裝更多項目。
3. 在左側小工具面板點選 HTML 小工具即可加入畫布，並在右側屬性面板調整參數，或點選 **編輯程式碼**／**新增小工具** 開啟內建 CodeMirror 編輯器（支援即時預覽、問題診斷與變數瀏覽）。
4. 按 **Ctrl+S** 儲存。
5. 可從屬性面板或程式碼編輯器將小工具匯出為 `.zip`，或從 **已儲存的設計** 將整份設計連同使用到的 HTML 小工具打包匯出為 `.zip`。

---

## 安裝路徑與套件結構

使用者安裝或建立的套件位於：

- **小工具：** `%APPDATA%\zerorgb\widgets\<id>\`
- **螢幕設計：** `%APPDATA%\zerorgb\designs\<id>\`

本機建立或以 `.zip` 匯入的套件在商店中會標記為 **本機（Local）**，商店更新永遠不會覆寫它們。

### 小工具套件（`widgets/<id>/`）

```text
my-widget/
  widget.json   # 必填：中繼資料、預設尺寸、最小尺寸、授權與可調參數 params[]
  widget.html   # 必填：MiniJinja HTML 模板
  style.css     # 選填：算繪前自動內嵌的樣式表
  assets/       # 選填：相對路徑圖片（PNG/JPEG/WebP/SVG）與字型（TTF/WOFF/WOFF2）
  preview.png   # 選填：預覽圖（<= 1 MB）
  README.md     # 選填：說明與資源授權紀錄
```

- `default_size` / `min_size`：加入畫布時的預設大小與最小可讀尺寸。建議使用彈性版面（`%`、flex、grid、`clamp()`），讓小工具縮放時仍維持整齊。
- `fps`（選填）：CSS `@keyframes` 動畫幀率（上限為裝置 `max_fps` 與 `30`）。
- 資源路徑必須為**相對路徑**（如 `assets/bg.png`）；絕對路徑、`..`、`http:`、`https:`、`file:` 與超過 1 MB 的 `data:` URL 皆會被拒絕。
- `.zip` 匯入／匯出會驗證所有路徑、拒絕執行檔與腳本，並限制總大小不超過 20 MB。

### 螢幕設計套件（`designs/<id>/`）

```text
my-design/
  design.json   # 必填：適用螢幕 targets、背景與正規化座標 (0..1) 的 widgets[]
  preview.png   # 選填：預覽圖（<= 1 MB）
```

---

## 模板變數（Context）

| 變數 | 欄位 | 說明 |
|---|---|---|
| `screen` | `width`, `height`, `round` | 小工具在畫布上的像素尺寸 |
| `now` | `hour`, `minute`, `second`, `hour12`, `ampm`, `year`, `month`, `day`, `weekday`, `weekday_short`, `iso_date` | 本機時間 |
| `sensors` | 感測器鍵值對照表 → `{ value, unit, label, min, max, frac }` | `frac` 為 `(value - min) / (max - min)` 夾限至 `0..1`；單位為 `℃`, `%`, `RPM`, `W`, `MHz`, `GB`, `KB/s` |
| `cpu` | `temp`, `load`, `clock`, `power` | `system:cpu.*` 捷徑（缺值時為未定義） |
| `gpu` | `temp`, `load`, `clock`, `power`, `vram` | `gpu0:*` 捷徑 |
| `ram` | `load`, `used`, `total` | `system:ram.*` 捷徑 |
| `fans` | `{ label, rpm }` 陣列 | 所有風扇轉速感測器 |
| `net` | `up`, `down` | 網路上下行捷徑 |
| `params` | 來自 `widget.json` 的使用者參數 | 可在屬性面板即時調整 |

缺少感測器時永遠不會顯示 `"undefined"`，請搭配 `{% if cpu.temp %}` 或 `| default("--")`。

---

## 過濾器與函式

- `fixed(n)` — 格式化為小數點後 `n` 位
- `int` — 四捨五入為整數
- `pct` — 將 `0..1` 比例乘以 100
- `clamp(a, b)` — 夾限數值於 `[a, b]`
- `unit` — 附加感測器單位（`{{ cpu.temp | unit }}` → `54.2℃`）
- `strftime(fmt)` — 格式化 `now`（`{{ now | strftime('%H:%M') }}`）
- `ring(frac, r, stroke[, cx, cy])` — 產生從 12 點鐘方向開始的 SVG `<path d="...">` 圓弧路徑，圓心預設為 `(r + stroke/2, r + stroke/2)`；viewBox 大於 `2r + stroke` 時請傳入底圈圓心 `cx`、`cy`，否則弧線會與底圈錯位。

---

## CSS 支援範圍（Takumi 2.23.2）

### 支援項目
- **排版：** Flexbox、CSS Grid、block、inline、`position: absolute` / `relative`、`z-index`、`calc()`、`var()`、`@property`
- **視覺：** `background-color`、`linear-gradient`、`radial-gradient`、`conic-gradient`、`border`、`border-radius`、`box-shadow`、`opacity`、`filter`、`clip-path`、`transform`
- **文字與字型：** 系統字型（`Segoe UI`、`Bahnschrift`、`Consolas`、`Microsoft JhengHei`）搭配逐字元 CJK / `℃` 後備字型，並支援 `@font-face`（`TTF`、`WOFF`、`WOFF2`）
- **SVG：** 行內 `<svg>` 元素
- **動畫（`@keyframes`）：** 實測支援 `transform`、`opacity`、`color` / `background-color`、`background-position` 與 `conic-gradient` 角度（搭配 `@property`）

### 不支援項目
- JavaScript、DOM 事件、`<script>`、CSS `transition`、`:hover`、`backdrop-filter`、外部網路 URL

---

## 效能建議

1. **不需要秒數時避免使用 `now.second`：** 未使用秒數的靜態小工具在數值穩定時每分鐘只會重繪一次。
2. **保持 `@keyframes` 輕量：** 靜態小工具幾乎不佔用 CPU；動畫小工具僅會重繪自身區域，也可在屬性面板關閉 **動畫** 開關。
3. **縮小背景或資源圖片尺寸：** 使用符合尺寸的圖片可大幅降低記憶體與解碼成本。

---

## 內建範例與投稿

- **小工具（`widgets/`）：** `cpu-gpu-card`、`stat-card`、`ring`
- **螢幕設計（`designs/`）：** `wide-dashboard`（1920×480）、`square-stats`（320×320）、`round-ring`（400×400 圓形），以及各種儀表／面板預設設計。

想把自己的小工具或螢幕設計投稿到商店，請參閱 [docs/widgets-contributing.zh-TW.md](widgets-contributing.zh-TW.md)。
