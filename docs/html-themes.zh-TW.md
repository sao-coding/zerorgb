# LCD 螢幕 HTML/CSS 主題指南

zerorgb 支援使用 **HTML + CSS** 與 **MiniJinja** 模板語法（例如 `{{ cpu.temp.value | fixed(0) }}℃`）自訂 LCD 螢幕與自訂畫布圖層。

> [!IMPORTANT]
> 模板由 **Takumi** 在 CPU 上直接算繪，**不使用瀏覽器 / WebView**，也**不執行 JavaScript**。

---

## 快速開始

1. 在 zerorgb 開啟 **顯示器**，選擇螢幕並將內容切換為 **HTML**。
2. 選擇三個內建範例之一（`wide-dashboard`、`square-stats`、`round-ring`），或按 **新增** 複製範例。
3. 按 **編輯** 開啟內建 CodeMirror 編輯器，支援即時後端預覽、問題診斷與即時變數瀏覽。
4. 按 **Ctrl+S** 儲存。

你也可以在 **自訂畫布** 的元件面板中加入 **HTML** 圖層，與內建小工具混排。

---

## 資料夾結構與 `theme.json`

主題位於 `%APPDATA%\zerorgb\html-themes\<id>\`：

```text
my-theme/
  theme.json    # 中繼資料、適用螢幕與可調參數
  theme.html    # 必填：MiniJinja HTML 模板
  style.css     # 選填：算繪前自動內嵌的樣式表
  assets/       # 選填：相對路徑圖片（PNG/JPEG/WebP/SVG）與字型（TTF/WOFF/WOFF2）
```

- `fps`（選填）：CSS `@keyframes` 動畫幀率（預設 `10`，上限為裝置 `max_fps` 與 `30`）。
- 資源路徑必須為**相對路徑**（如 `assets/bg.png`）；絕對路徑、`..`、`http:`、`https:`、`file:` 與超過 1 MB 的 `data:` URL 皆會被拒絕。
- `.zip` 匯入／匯出會驗證所有路徑、拒絕執行檔，並限制解壓後總大小不超過 20 MB。

---

## 模板變數（Context）

| 變數 | 欄位 | 說明 |
|---|---|---|
| `screen` | `width`, `height`, `round` | 目標螢幕（或畫布圖層）尺寸 |
| `now` | `hour`, `minute`, `second`, `hour12`, `ampm`, `year`, `month`, `day`, `weekday`, `weekday_short`, `iso_date` | 本機時間 |
| `sensors` | 感測器鍵值對照表 → `{ value, unit, label, min, max, frac }` | `frac` 為 `(value - min) / (max - min)` 夾限至 `0..1`；單位為 `℃`, `%`, `RPM`, `W`, `MHz`, `GB`, `KB/s` |
| `cpu` | `temp`, `load`, `clock`, `power` | `system:cpu.*` 捷徑（缺值時為未定義） |
| `gpu` | `temp`, `load`, `clock`, `power`, `vram` | `gpu0:*` 捷徑 |
| `ram` | `load`, `used`, `total` | `system:ram.*` 捷徑 |
| `fans` | `{ label, rpm }` 陣列 | 所有風扇轉速感測器 |
| `net` | `up`, `down` | 網路上下行捷徑 |
| `params` | 來自 `theme.json` 的使用者參數 | 可在 UI 表單即時調整 |

缺少感測器時永遠不會顯示 `"undefined"`，請搭配 `{% if cpu.temp %}` 或 `| default("--")`。

---

## 過濾器與函式

- `fixed(n)` — 格式化為小數點後 `n` 位
- `int` — 四捨五入為整數
- `pct` — 將 `0..1` 比例乘以 100
- `clamp(a, b)` — 夾限數值於 `[a, b]`
- `unit` — 附加感測器單位（`{{ cpu.temp | unit }}` → `54.2℃`）
- `strftime(fmt)` — 格式化 `now`（`{{ now | strftime('%H:%M') }}`）
- `ring(frac, r, stroke[, cx, cy])` — 產生從 12 點鐘方向開始的 SVG `<path d="...">` 圓弧路徑，圓心預設為 `(r + stroke/2, r + stroke/2)`；viewBox 大於 `2r + stroke` 時請傳入底圈圓心 `cx`、`cy`，否則弧線會與底圈錯位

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

1. **不需要秒數時避免使用 `now.second`：** 未使用秒數的靜態模板在數值穩定時每分鐘只會重繪一次。
2. **保持 `@keyframes` 輕量：** 靜態主題幾乎不佔用 CPU；動畫主題預設為 `10` FPS，可在參數表單調整 FPS 或關閉 **動畫** 開關。
3. **縮小背景圖片尺寸：** 使用符合螢幕解析度的圖片可大幅降低記憶體與解碼成本。

---

## 內建範例說明

- **`wide-dashboard` (1920×480)：** 四欄 CSS Grid，顯示時鐘、CPU/GPU 溫度圓環與負載長條、記憶體與功耗，搭配呼吸狀態燈。
- **`square-stats` (320×320)：** 主感測器大數字、時間與兩條進度條（CPU 負載與記憶體）。
- **`round-ring` (400×400 圓形)：** 以 `ring()` 繪製 `params.sensor1` 圓環，搭配緩慢旋轉的外圈虛線動畫。
