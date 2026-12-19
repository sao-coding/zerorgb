//! Built-in example HTML themes shipped with zerorgb.

use crate::theme::{ParamType, ThemeManifest, ThemePackage, ThemeParam, ThemeTarget};
use std::collections::HashMap;

pub struct ExampleThemeDef {
    pub id: &'static str,
    pub manifest_json: &'static str,
    pub html: &'static str,
    pub css: &'static str,
}

pub fn example_themes() -> Vec<ExampleThemeDef> {
    vec![
        ExampleThemeDef {
            id: "wide-dashboard",
            manifest_json: WIDE_MANIFEST,
            html: WIDE_HTML,
            css: WIDE_CSS,
        },
        ExampleThemeDef {
            id: "square-stats",
            manifest_json: SQUARE_MANIFEST,
            html: SQUARE_HTML,
            css: SQUARE_CSS,
        },
        ExampleThemeDef {
            id: "round-ring",
            manifest_json: ROUND_MANIFEST,
            html: ROUND_HTML,
            css: ROUND_CSS,
        },
    ]
}

pub fn load_example_theme(id: &str) -> Option<ThemePackage> {
    let def = example_themes().into_iter().find(|e| e.id == id)?;
    let manifest: ThemeManifest = serde_json::from_str(def.manifest_json).ok()?;
    Some(ThemePackage {
        manifest,
        html: def.html.to_owned(),
        css: def.css.to_owned(),
        dir: None,
    })
}

/// Ensures `wide-dashboard`, `square-stats`, and `round-ring` exist in `themes_root`
/// if they are not already present on disk.
pub fn seed_example_themes(themes_root: &std::path::Path) -> crate::error::Result<()> {
    for def in example_themes() {
        let dir = themes_root.join(def.id);
        if !dir.join("theme.html").is_file() {
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join("theme.json"), def.manifest_json)?;
            std::fs::write(dir.join("theme.html"), def.html)?;
            std::fs::write(dir.join("style.css"), def.css)?;
        }
    }
    Ok(())
}

// Keep unused import lint quiet when ParamType/ThemeParam/ThemeTarget/HashMap are referenced only in docs/tests
const _: fn() = || {
    let _ = std::any::type_name::<(ParamType, ThemeParam, ThemeTarget, HashMap<String, String>)>();
};

const WIDE_MANIFEST: &str = r##"{
  "id": "wide-dashboard",
  "name": "Wide Dashboard",
  "author": "zerorgb",
  "version": "1.0.0",
  "fps": 10,
  "targets": [
    { "width": 1920, "height": 480 },
    { "aspect": "wide" }
  ],
  "params": [
    {
      "key": "accent",
      "type": "color",
      "default": "#00e5ff",
      "label": { "en": "Accent Color", "zh-TW": "主色", "zh-CN": "主色", "ja": "アクセント色" }
    },
    {
      "key": "title",
      "type": "text",
      "default": "SYSTEM MONITOR",
      "label": { "en": "Title", "zh-TW": "標題", "zh-CN": "标题", "ja": "タイトル" }
    },
    {
      "key": "show_seconds",
      "type": "bool",
      "default": false,
      "label": { "en": "Show Seconds", "zh-TW": "顯示秒數", "zh-CN": "显示秒数", "ja": "秒を表示" }
    }
  ]
}"##;

const WIDE_HTML: &str = r##"<!-- Wide Dashboard (1920x480): CPU & GPU rings + bars with a large clock -->
<div class="dashboard" style="--accent: {{ params.accent | default('#00e5ff') }};">
  <!-- Left column: Clock & Date -->
  <div class="panel clock-panel">
    <div class="header-row">
      <span class="pulse-dot"></span>
      <span class="title">{{ params.title | default('SYSTEM MONITOR') }}</span>
    </div>
    <div class="clock-time">
      {% if params.show_seconds %}
        {{ now | strftime('%H:%M:%S') }}
      {% else %}
        {{ now | strftime('%H:%M') }}
      {% endif %}
    </div>
    <div class="clock-date">{{ now.weekday_short }} · {{ now.iso_date }}</div>
  </div>

  <!-- Center column: CPU Temp Ring + Load Bar -->
  <div class="panel metric-panel">
    <div class="panel-label">CPU</div>
    <div class="ring-wrap">
      <svg width="200" height="200" viewBox="0 0 200 200">
        <circle cx="100" cy="100" r="84" fill="none" stroke="#1e293b" stroke-width="16" />
        {% if cpu.temp %}
        <path d="{{ ring(cpu.temp.frac, 84, 16) }}" fill="none" stroke="{{ params.accent | default('#00e5ff') }}" stroke-width="16" stroke-linecap="round" />
        {% endif %}
      </svg>
      <div class="ring-center">
        <div class="ring-val">{{ cpu.temp.value | fixed(0) | default('--') }}<span class="ring-unit">℃</span></div>
        <div class="ring-sub">TEMP</div>
      </div>
    </div>
    <div class="bar-block">
      <div class="bar-header">
        <span>LOAD</span>
        <span>{{ cpu.load.value | fixed(0) | default('--') }}%</span>
      </div>
      <div class="bar-track">
        <div class="bar-fill" style="width: {{ cpu.load.frac | default(0) | pct | clamp(0, 100) | fixed(1) }}%;"></div>
      </div>
    </div>
  </div>

  <!-- Right column: GPU Temp Ring + Load Bar -->
  <div class="panel metric-panel">
    <div class="panel-label">GPU</div>
    <div class="ring-wrap">
      <svg width="200" height="200" viewBox="0 0 200 200">
        <circle cx="100" cy="100" r="84" fill="none" stroke="#1e293b" stroke-width="16" />
        {% if gpu.temp %}
        <path d="{{ ring(gpu.temp.frac, 84, 16) }}" fill="none" stroke="#a855f7" stroke-width="16" stroke-linecap="round" />
        {% endif %}
      </svg>
      <div class="ring-center">
        <div class="ring-val">{{ gpu.temp.value | fixed(0) | default('--') }}<span class="ring-unit">℃</span></div>
        <div class="ring-sub">TEMP</div>
      </div>
    </div>
    <div class="bar-block">
      <div class="bar-header">
        <span>LOAD</span>
        <span>{{ gpu.load.value | fixed(0) | default('--') }}%</span>
      </div>
      <div class="bar-track">
        <div class="bar-fill gpu-fill" style="width: {{ gpu.load.frac | default(0) | pct | clamp(0, 100) | fixed(1) }}%;"></div>
      </div>
    </div>
  </div>

  <!-- Far right column: RAM & Fans summary -->
  <div class="panel stats-panel">
    <div class="stat-card">
      <div class="stat-label">MEMORY</div>
      <div class="stat-value">{{ ram.load.value | fixed(0) | default('--') }}<span class="stat-unit">%</span></div>
      <div class="bar-track">
        <div class="bar-fill" style="width: {{ ram.load.frac | default(0) | pct | clamp(0, 100) | fixed(1) }}%;"></div>
      </div>
    </div>
    <div class="stat-card">
      <div class="stat-label">CPU POWER</div>
      <div class="stat-value">{{ cpu.power.value | fixed(0) | default('--') }}<span class="stat-unit">W</span></div>
    </div>
    <div class="stat-card">
      <div class="stat-label">GPU POWER</div>
      <div class="stat-value">{{ gpu.power.value | fixed(0) | default('--') }}<span class="stat-unit">W</span></div>
    </div>
  </div>
</div>
"##;

const WIDE_CSS: &str = r#"* {
  box-sizing: border-box;
  margin: 0;
  padding: 0;
}

.dashboard {
  width: 100vw;
  height: 100vh;
  background: radial-gradient(circle at 20% 50%, #0f172a 0%, #020617 100%);
  color: #f8fafc;
  font-family: "Segoe UI", "Microsoft JhengHei", sans-serif;
  display: grid;
  grid-template-columns: 1.35fr 1fr 1fr 0.9fr;
  gap: 24px;
  padding: 28px 36px;
}

.panel {
  background: rgba(15, 23, 42, 0.78);
  border: 1px solid rgba(148, 163, 184, 0.16);
  border-radius: 24px;
  padding: 24px 28px;
  display: flex;
  flex-direction: column;
  justify-content: space-between;
}

.header-row {
  display: flex;
  align-items: center;
  gap: 12px;
}

/* Subtle 3-second breathing status dot */
@keyframes pulse {
  0%, 100% { opacity: 1; transform: scale(1); }
  50% { opacity: 0.35; transform: scale(0.82); }
}

.pulse-dot {
  width: 12px;
  height: 12px;
  border-radius: 999px;
  background: var(--accent);
  animation: pulse 3s ease-in-out infinite;
}

.title {
  font-size: 20px;
  font-weight: 700;
  letter-spacing: 2px;
  color: #94a3b8;
}

.clock-time {
  font-family: "Bahnschrift", "Segoe UI", sans-serif;
  font-size: 132px;
  font-weight: 700;
  line-height: 1;
  color: #f8fafc;
}

.clock-date {
  font-size: 26px;
  color: var(--accent);
  font-weight: 600;
  letter-spacing: 1px;
}

.metric-panel {
  align-items: center;
}

.panel-label {
  font-size: 22px;
  font-weight: 700;
  letter-spacing: 3px;
  color: #94a3b8;
  align-self: flex-start;
}

.ring-wrap {
  position: relative;
  width: 200px;
  height: 200px;
  display: flex;
  align-items: center;
  justify-content: center;
}

.ring-center {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
}

.ring-val {
  font-size: 56px;
  font-weight: 700;
  line-height: 1;
}

.ring-unit {
  font-size: 24px;
  color: #94a3b8;
  margin-left: 2px;
}

.ring-sub {
  font-size: 16px;
  letter-spacing: 2px;
  color: #64748b;
  margin-top: 6px;
}

.bar-block {
  width: 100%;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.bar-header {
  display: flex;
  justify-content: space-between;
  font-size: 18px;
  font-weight: 600;
  color: #cbd5e1;
}

.bar-track {
  width: 100%;
  height: 12px;
  background: #1e293b;
  border-radius: 999px;
  overflow: hidden;
}

.bar-fill {
  height: 100%;
  background: var(--accent);
  border-radius: 999px;
}

.gpu-fill {
  background: #a855f7;
}

.stats-panel {
  gap: 16px;
}

.stat-card {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.stat-label {
  font-size: 15px;
  font-weight: 700;
  letter-spacing: 2px;
  color: #64748b;
}

.stat-value {
  font-size: 40px;
  font-weight: 700;
  line-height: 1.1;
}

.stat-unit {
  font-size: 20px;
  color: #94a3b8;
  margin-left: 4px;
}
"#;

const SQUARE_MANIFEST: &str = r##"{
  "id": "square-stats",
  "name": "Square Stats",
  "author": "zerorgb",
  "version": "1.0.0",
  "fps": 10,
  "targets": [
    { "width": 320, "height": 320 },
    { "aspect": "square" }
  ],
  "params": [
    {
      "key": "accent",
      "type": "color",
      "default": "#22d3ee",
      "label": { "en": "Accent Color", "zh-TW": "主色", "zh-CN": "主色", "ja": "アクセント色" }
    },
    {
      "key": "sensor1",
      "type": "sensor",
      "default": "system:cpu.temp",
      "label": { "en": "Primary Sensor", "zh-TW": "主要感測器", "zh-CN": "主要传感器", "ja": "メインセンサー" }
    }
  ]
}"##;

const SQUARE_HTML: &str = r#"<!-- Square Stats (320x320): One big value, two bars, and the time -->
{% set primary = sensors[params.sensor1] %}
<div class="card" style="--accent: {{ params.accent | default('#22d3ee') }};">
  <div class="top-row">
    <div class="label-wrap">
      <span class="live-dot"></span>
      <span class="label">{{ primary.label | default('CPU TEMP') }}</span>
    </div>
    <span class="time">{{ now | strftime('%H:%M') }}</span>
  </div>

  <div class="hero">
    <span class="hero-num">{{ primary.value | fixed(0) | default('--') }}</span>
    <span class="hero-unit">{{ primary.unit | default('') }}</span>
  </div>

  <div class="bars">
    <div class="bar-item">
      <div class="bar-meta">
        <span>CPU LOAD</span>
        <span>{{ cpu.load.value | fixed(0) | default('--') }}%</span>
      </div>
      <div class="track">
        <div class="fill" style="width: {{ cpu.load.frac | default(0) | pct | clamp(0, 100) | fixed(1) }}%;"></div>
      </div>
    </div>

    <div class="bar-item">
      <div class="bar-meta">
        <span>RAM</span>
        <span>{{ ram.load.value | fixed(0) | default('--') }}%</span>
      </div>
      <div class="track">
        <div class="fill alt" style="width: {{ ram.load.frac | default(0) | pct | clamp(0, 100) | fixed(1) }}%;"></div>
      </div>
    </div>
  </div>
</div>
"#;

const SQUARE_CSS: &str = r#"* {
  box-sizing: border-box;
  margin: 0;
  padding: 0;
}

.card {
  width: 100vw;
  height: 100vh;
  background: linear-gradient(160deg, #0f172a 0%, #020617 100%);
  color: #f8fafc;
  font-family: "Segoe UI", "Microsoft JhengHei", sans-serif;
  padding: 24px;
  display: flex;
  flex-direction: column;
  justify-content: space-between;
}

.top-row {
  display: flex;
  justify-content: space-between;
  align-items: center;
}

.label-wrap {
  display: flex;
  align-items: center;
  gap: 8px;
}

@keyframes blink {
  0%, 100% { opacity: 1; }
  50% { opacity: 0.3; }
}

.live-dot {
  width: 8px;
  height: 8px;
  border-radius: 999px;
  background: var(--accent);
  animation: blink 2s ease-in-out infinite;
}

.label {
  font-size: 14px;
  font-weight: 700;
  letter-spacing: 1.5px;
  color: #94a3b8;
  text-transform: uppercase;
}

.time {
  font-family: "Consolas", monospace;
  font-size: 16px;
  font-weight: 700;
  color: var(--accent);
}

.hero {
  display: flex;
  align-items: baseline;
  justify-content: center;
  gap: 4px;
}

.hero-num {
  font-family: "Bahnschrift", "Segoe UI", sans-serif;
  font-size: 108px;
  font-weight: 700;
  line-height: 1;
}

.hero-unit {
  font-size: 32px;
  color: #94a3b8;
  font-weight: 600;
}

.bars {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.bar-item {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.bar-meta {
  display: flex;
  justify-content: space-between;
  font-size: 14px;
  font-weight: 600;
  color: #cbd5e1;
}

.track {
  width: 100%;
  height: 10px;
  background: #1e293b;
  border-radius: 999px;
  overflow: hidden;
}

.fill {
  height: 100%;
  background: var(--accent);
  border-radius: 999px;
}

.fill.alt {
  background: #38bdf8;
}
"#;

const ROUND_MANIFEST: &str = r##"{
  "id": "round-ring",
  "name": "Round Ring",
  "author": "zerorgb",
  "version": "1.0.0",
  "fps": 15,
  "targets": [
    { "width": 400, "height": 400 },
    { "aspect": "round" }
  ],
  "params": [
    {
      "key": "accent",
      "type": "color",
      "default": "#00e5ff",
      "label": { "en": "Accent Color", "zh-TW": "主色", "zh-CN": "主色", "ja": "アクセント色" }
    },
    {
      "key": "sensor1",
      "type": "sensor",
      "default": "system:cpu.temp",
      "label": { "en": "Sensor", "zh-TW": "感測器", "zh-CN": "传感器", "ja": "センサー" }
    },
    {
      "key": "label",
      "type": "text",
      "default": "CPU",
      "label": { "en": "Label", "zh-TW": "標籤", "zh-CN": "标签", "ja": "ラベル" }
    }
  ]
}"##;

const ROUND_HTML: &str = r##"<!-- Round Ring (400x400 round): Single ring gauge with a slowly rotating outer accent -->
{% set s = sensors[params.sensor1] %}
<div class="dial" style="--accent: {{ params.accent | default('#00e5ff') }};">
  <!-- Slowly rotating decorative accent ring -->
  <div class="orbit-ring"></div>

  <!-- Main SVG arc gauge -->
  <svg class="gauge-svg" width="360" height="360" viewBox="0 0 360 360">
    <circle cx="180" cy="180" r="154" fill="none" stroke="#1e293b" stroke-width="24" />
    {% if s %}
    <path d="{{ ring(s.frac, 154, 24) }}" fill="none" stroke="{{ params.accent | default('#00e5ff') }}" stroke-width="24" stroke-linecap="round" />
    {% endif %}
  </svg>

  <div class="center-readout">
    <div class="tag">{{ params.label | default('CPU') }}</div>
    <div class="val">{{ s.value | fixed(0) | default('--') }}</div>
    <div class="unit">{{ s.unit | default('') }}</div>
  </div>
</div>
"##;

const ROUND_CSS: &str = r#"* {
  box-sizing: border-box;
  margin: 0;
  padding: 0;
}

.dial {
  position: relative;
  width: 100vw;
  height: 100vh;
  background: radial-gradient(circle at center, #0f172a 0%, #020617 75%);
  color: #f8fafc;
  font-family: "Segoe UI", "Microsoft JhengHei", sans-serif;
  display: flex;
  align-items: center;
  justify-content: center;
}

@keyframes spin {
  from { transform: rotate(0deg); }
  to { transform: rotate(360deg); }
}

.orbit-ring {
  position: absolute;
  width: 384px;
  height: 384px;
  border-radius: 999px;
  border: 2px dashed rgba(255, 255, 255, 0.12);
  border-top-color: var(--accent);
  animation: spin 8s linear infinite;
}

.gauge-svg {
  position: relative;
}

.center-readout {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
}

.tag {
  font-size: 24px;
  font-weight: 700;
  letter-spacing: 4px;
  color: #94a3b8;
  margin-bottom: 6px;
}

.val {
  font-family: "Bahnschrift", "Segoe UI", sans-serif;
  font-size: 112px;
  font-weight: 700;
  line-height: 1;
}

.unit {
  font-size: 28px;
  font-weight: 600;
  color: var(--accent);
  margin-top: 8px;
}
"#;
