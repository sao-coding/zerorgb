# HTML/CSS Widgets and Screen Designs

zerorgb lets you build custom LCD screen layouts (**Designs**) by combining a background, built-in widgets, and **HTML + CSS widgets** using **MiniJinja** template syntax (`{{ cpu.temp.value | fixed(0) }}℃`).

> [!IMPORTANT]
> HTML widgets are rendered on the CPU by **Takumi** at each widget's own size and composited onto the screen. There is **no WebView** and **no JavaScript**.

---

## Quick Start

1. Open **Displays** in zerorgb, select a screen, and set Content to **Design**.
2. Open **Templates** to load a built-in design (`wide-dashboard`, `square-stats`, `round-ring`, or gauge/panel presets), or browse the **Widgets** and **Designs** tabs in the Store (**Plugins** page).
3. Click any HTML widget in the palette to place it on the canvas, adjust its parameters in the properties panel, or click **Edit code** / **New widget** to open the built-in CodeMirror editor with live preview, diagnostics, and a variable browser.
4. Press **Ctrl+S** to save.
5. Share your work by exporting a widget (`.zip`) from the properties panel / code editor, or exporting a full design (`.zip`, bundled with its HTML widgets) from **Saved Designs**.

---

## Install & Package Layout

Installed and user-created packages live in:

- **Widgets:** `%APPDATA%\zerorgb\widgets\<id>\`
- **Designs:** `%APPDATA%\zerorgb\designs\<id>\`

Local or `.zip`-imported packages are marked **Local** in the Store and are never overwritten by store updates.

### Widget package (`widgets/<id>/`)

```text
my-widget/
  widget.json   # required: metadata, default_size, min_size, license, and params[]
  widget.html   # required: MiniJinja HTML template
  style.css     # optional: stylesheet inlined before rendering
  assets/       # optional: relative images (PNG/JPEG/WebP/SVG) and fonts (TTF/WOFF/WOFF2)
  preview.png   # optional: preview image (<= 1 MB)
  README.md     # optional: description and asset license notes
```

#### `widget.json`

```json
{
  "id": "my-widget",
  "name": "My Widget",
  "author": "you",
  "version": "1.0.0",
  "license": "MIT",
  "default_size": { "w": 280, "h": 150 },
  "min_size": { "w": 120, "h": 80 },
  "aspect": 1,
  "fps": 10,
  "tags": ["gauge", "card"],
  "min_app_version": "0.2.0",
  "params": [
    { "key": "accent", "type": "color", "default": "#00e5ff", "label": { "en": "Accent", "zh-TW": "主色" } },
    { "key": "sensor", "type": "sensor", "default": "system:cpu.temp" },
    { "key": "label", "type": "text", "default": "CPU" },
    { "key": "show_bar", "type": "bool", "default": true },
    { "key": "size", "type": "number", "min": 10, "max": 200, "default": 64 }
  ]
}
```

- `default_size` / `min_size`: pixel sizes used when adding the widget to a design and validating readability. Use flexible CSS (`%`, flex, grid, `clamp()`) so the widget adapts smoothly when resized.
- `fps` (optional): target frame rate for CSS `@keyframes` animations (capped at device `max_fps` and `30`).
- Asset paths in `widget.html` / `style.css` must be **relative** (e.g. `assets/bg.png`). Absolute paths, `..`, `http:`, `https:`, `file:`, and `data:` URLs above 1 MB are rejected.
- `.zip` export/import validates all paths, rejects executables/scripts, and caps total size at 20 MB.

### Design package (`designs/<id>/`)

```text
my-design/
  design.json   # required: targets, background, and normalized (0..1) widgets[]
  preview.png   # optional: preview image (<= 1 MB)
```

```json
{
  "id": "my-design",
  "name": "My Design",
  "version": "1.0.0",
  "author": "you",
  "license": "MIT",
  "targets": [{ "width": 1920, "height": 480 }, { "aspect": "wide" }],
  "background_color": "#050a18",
  "widgets": [
    {
      "x": 0.05, "y": 0.08, "w": 0.30, "h": 0.84,
      "kind": { "type": "html", "widget": "my-widget", "version": "1.0.0", "params": { "label": "CPU" } }
    }
  ]
}
```

---

## Template Context

| Variable | Fields | Notes |
|---|---|---|
| `screen` | `width`, `height`, `round` | Widget bounding-box size in pixels |
| `now` | `hour`, `minute`, `second`, `hour12`, `ampm`, `year`, `month`, `day`, `weekday`, `weekday_short`, `iso_date` | Local time |
| `sensors` | Map of sensor key → `{ value, unit, label, min, max, frac }` | `frac` is `(value - min) / (max - min)` clamped to `0..1`. Units: `℃`, `%`, `RPM`, `W`, `MHz`, `GB`, `KB/s` |
| `cpu` | `temp`, `load`, `clock`, `power` | Shortcuts to `system:cpu.*` (undefined if missing) |
| `gpu` | `temp`, `load`, `clock`, `power`, `vram` | Shortcuts to `gpu0:*` |
| `ram` | `load`, `used`, `total` | Shortcuts to `system:ram.*` |
| `fans` | List of `{ label, rpm }` | All RPM sensors |
| `net` | `up`, `down` | Network throughput shortcuts |
| `params` | Key/value map from `widget.json` `params` | Customized in the UI properties panel |

Missing sensors never print `"undefined"`. Use `{% if cpu.temp %}` or `| default("--")`.

---

## Filters and Functions

- `fixed(n)` — format number with `n` decimals (`{{ cpu.temp.value | fixed(1) }}`)
- `int` — round to integer (`{{ cpu.load.value | int }}`)
- `pct` — multiply `0..1` fraction by 100 (`{{ cpu.load.frac | pct | int }}`)
- `clamp(a, b)` — clamp number to `[a, b]`
- `unit` — append sensor unit (`{{ cpu.temp | unit }}` → `54.2℃`, or `{{ val | unit("℃") }}`)
- `strftime(fmt)` — format `now` (`{{ now | strftime('%H:%M') }}`)
- `ring(frac, r, stroke[, cx, cy])` — SVG `<path d="...">` arc starting at 12 o'clock, centered at `(r + stroke/2, r + stroke/2)` unless `cx`/`cy` are given. Pass the track circle's center when the viewBox is larger than `2r + stroke`, otherwise the arc is offset from the track.

---

## Supported CSS (Takumi 2.23.2)

### Supported
- **Layout:** Flexbox, CSS Grid, block, inline, `position: absolute` / `relative`, `z-index`, `calc()`, `var()`, `@property`
- **Visuals:** `background-color`, `linear-gradient`, `radial-gradient`, `conic-gradient`, `border`, `border-radius`, `box-shadow`, `opacity`, `filter`, `clip-path`, `transform` (2D/3D), `mix-blend-mode`
- **Text & Fonts:** System fonts (`Segoe UI`, `Bahnschrift`, `Consolas`, `Microsoft JhengHei`) with automatic per-glyph CJK/symbol (`℃`) fallback, plus `@font-face` (`TTF`, `WOFF`, `WOFF2`)
- **SVG:** Inline `<svg>` elements (`<circle>`, `<path>`, `<rect>`, etc.)
- **Animations (`@keyframes`):** Tested and verified working for `transform`, `opacity`, `color` / `background-color`, `background-position`, and `conic-gradient` angles (via `@property --angle { syntax: '<angle>'; ... }`).

### Not Supported
- JavaScript, DOM events, `<script>`
- CSS `transition`, `:hover` / interactive states, `backdrop-filter`, external network URLs (`http:` / `https:`)

---

## Drawing Rings and Bars

### Ring with inline `<svg>` + `ring()`
```html
<svg width="200" height="200" viewBox="0 0 200 200">
  <circle cx="100" cy="100" r="84" fill="none" stroke="#1e293b" stroke-width="16" />
  {% if cpu.temp %}
  <path d="{{ ring(cpu.temp.frac, 84, 16, 100, 100) }}" fill="none" stroke="#00e5ff" stroke-width="16" stroke-linecap="round" />
  {% endif %}
</svg>
```

### Ring with `conic-gradient`
```css
.ring {
  width: 200px; height: 200px; border-radius: 999px;
  background: conic-gradient(#00e5ff calc(var(--pct) * 1%), #1e293b 0);
}
```

### Progress Bar
```html
<div style="width:100%;height:12px;background:#1e293b;border-radius:999px;overflow:hidden;">
  <div style="height:100%;width:{{ cpu.load.frac | default(0) | pct | clamp(0,100) | fixed(1) }}%;background:#00e5ff;"></div>
</div>
```

---

## Performance Tips

1. **Avoid `now.second` unless needed:** Widgets without `now.second` or `%S` only re-render once per minute when sensors are steady.
2. **Keep `@keyframes` lightweight:** Static widgets use near-0% CPU. Animated widgets re-render only their own bounding box at `fps` (or toggle **Animations** off in the properties panel).
3. **Keep asset images sized appropriately:** Oversized images slow down decoding and increase memory use.

---

## Built-in Examples & Contributing

- **Widgets (`widgets/`):** `cpu-gpu-card`, `stat-card`, `ring`
- **Designs (`designs/`):** `wide-dashboard` (1920×480), `square-stats` (320×320), `round-ring` (400×400 round), plus gauge and panel presets.

Want to share your widget or design in the Store? See [docs/widgets-contributing.md](widgets-contributing.md).
