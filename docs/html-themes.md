# HTML/CSS Themes for LCD Screens

zerorgb lets you design custom LCD screens and Custom Canvas layers using **HTML + CSS** with **MiniJinja** template tags (`{{ cpu.temp.value | fixed(0) }}℃`).

> [!IMPORTANT]
> Templates are rendered on the CPU by **Takumi** (not a web browser). There is **no WebView** and **no JavaScript**.

---

## Quick Start

1. Open **Displays** in zerorgb, select a screen, and switch Content to **HTML**.
2. Pick one of the three built-in examples (`wide-dashboard`, `square-stats`, `round-ring`), or click **New** to copy one.
3. Click **Edit** to open the built-in CodeMirror editor with live backend preview, problem diagnostics, and a live variable browser.
4. Press **Ctrl+S** to save.

You can also add an **HTML** layer inside the **Custom Canvas** editor to mix HTML templates with built-in widgets.

---

## Folder Layout & `theme.json`

Themes live in `%APPDATA%\zerorgb\html-themes\<id>\`:

```text
my-theme/
  theme.json    # metadata, target screens, and user-editable params
  theme.html    # required: MiniJinja HTML template
  style.css     # optional: stylesheet inlined before rendering
  assets/       # optional: relative images (PNG/JPEG/WebP/SVG) and fonts (TTF/WOFF/WOFF2)
```

### `theme.json`

```json
{
  "id": "my-theme",
  "name": "My Theme",
  "author": "you",
  "version": "1.0.0",
  "fps": 10,
  "targets": [
    { "width": 1920, "height": 480 },
    { "aspect": "square" },
    { "aspect": "round" }
  ],
  "params": [
    { "key": "accent", "type": "color", "default": "#00e5ff", "label": { "en": "Accent", "zh-TW": "主色" } },
    { "key": "sensor1", "type": "sensor", "default": "system:cpu.temp" },
    { "key": "title", "type": "text", "default": "MY PC" },
    { "key": "show_seconds", "type": "bool", "default": false },
    { "key": "size", "type": "number", "min": 10, "max": 200, "default": 64 }
  ]
}
```

- `fps` (optional): target frame rate for CSS `@keyframes` animations (defaults to `10`, capped at device `max_fps` and `30`).
- Asset paths in `theme.html` / `style.css` must be **relative** (e.g. `assets/bg.png`). Absolute paths, `..`, `http:`, `https:`, `file:`, and `data:` URLs above 1 MB are rejected.
- `.zip` export/import validates all paths, rejects executables, and caps uncompressed size at 20 MB.

---

## Template Context

| Variable | Fields | Notes |
|---|---|---|
| `screen` | `width`, `height`, `round` | Target screen size (or layer size inside Canvas) |
| `now` | `hour`, `minute`, `second`, `hour12`, `ampm`, `year`, `month`, `day`, `weekday`, `weekday_short`, `iso_date` | Local time |
| `sensors` | Map of sensor key → `{ value, unit, label, min, max, frac }` | `frac` is `(value - min) / (max - min)` clamped to `0..1`. Units: `℃`, `%`, `RPM`, `W`, `MHz`, `GB`, `KB/s` |
| `cpu` | `temp`, `load`, `clock`, `power` | Shortcuts to `system:cpu.*` (undefined if missing) |
| `gpu` | `temp`, `load`, `clock`, `power`, `vram` | Shortcuts to `gpu0:*` |
| `ram` | `load`, `used`, `total` | Shortcuts to `system:ram.*` |
| `fans` | List of `{ label, rpm }` | All RPM sensors |
| `net` | `up`, `down` | Network throughput shortcuts |
| `params` | Key/value map from `theme.json` `params` | Customized in the UI |

Missing sensors never print `"undefined"`. Use `{% if cpu.temp %}` or `| default("--")`.

---

## Filters and Functions

- `fixed(n)` — format number with `n` decimals (`{{ cpu.temp.value | fixed(1) }}`)
- `int` — round to integer (`{{ cpu.load.value | int }}`)
- `pct` — multiply `0..1` fraction by 100 (`{{ cpu.load.frac | pct | int }}`)
- `clamp(a, b)` — clamp number to `[a, b]`
- `unit` — append sensor unit (`{{ cpu.temp | unit }}` → `54.2℃`, or `{{ val | unit("℃") }}`)
- `strftime(fmt)` — format `now` (`{{ now | strftime('%H:%M') }}`)
- `ring(frac, r, stroke[, cx, cy])` — SVG `<path d="...">` arc starting at 12 o'clock, centered at `(r + stroke/2, r + stroke/2)` unless `cx`/`cy` are given. Pass the track circle's center when the viewBox is larger than `2r + stroke`, otherwise the arc is offset from the track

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

1. **Avoid `now.second` unless needed:** Templates without `now.second` or `%S` only re-render once per minute when sensors are steady.
2. **Keep `@keyframes` lightweight:** Static themes use near-0% CPU. Animated themes render at `fps` (default 10, user-adjustable, or toggle **Animations** off).
3. **Keep asset images sized to the screen:** Large images slow down decoding and increase memory use.

---

## Built-in Examples

- **`wide-dashboard` (1920×480):** 4-column CSS Grid showing clock/date, CPU & GPU temperature rings + load bars, RAM & power stats, and a subtle pulsing status dot.
- **`square-stats` (320×320):** Hero sensor readout, time, and two progress bars (CPU load & RAM) with a blinking live indicator.
- **`round-ring` (400×400 round):** Single `ring()` gauge for `params.sensor1` with a slowly rotating dashed orbit ring (`@keyframes spin`).
