//! Template context and MiniJinja filters/functions.

use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
#[cfg(feature = "engine")]
use minijinja::{Environment, Error as MjError, ErrorKind, Value};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use zerorgb_core::sensor::SensorUnit;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenCtx {
    pub width: u32,
    pub height: u32,
    pub round: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NowCtx {
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub hour12: u32,
    pub ampm: String,
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub weekday: String,
    pub weekday_short: String,
    pub iso_date: String,
}

impl NowCtx {
    pub fn from_local() -> Self {
        Self::from_naive(Local::now().naive_local())
    }

    pub fn from_datetime(dt: DateTime<Local>) -> Self {
        Self::from_naive(dt.naive_local())
    }

    pub fn from_naive(dt: NaiveDateTime) -> Self {
        let hour = dt.hour();
        let (is_pm, hour12) = dt.hour12();
        Self {
            hour,
            minute: dt.minute(),
            second: dt.second(),
            hour12,
            ampm: if is_pm { "PM" } else { "AM" }.to_owned(),
            year: dt.year(),
            month: dt.month(),
            day: dt.day(),
            weekday: dt.format("%A").to_string(),
            weekday_short: dt.format("%a").to_string(),
            iso_date: dt.format("%Y-%m-%d").to_string(),
        }
    }

    pub fn to_naive_datetime(&self) -> Option<NaiveDateTime> {
        let d = NaiveDate::from_ymd_opt(self.year, self.month, self.day)?;
        let t = NaiveTime::from_hms_opt(self.hour, self.minute, self.second)?;
        Some(NaiveDateTime::new(d, t))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensorCtx {
    pub value: f32,
    pub unit: String,
    pub label: String,
    pub min: f32,
    pub max: f32,
    pub frac: f32,
}

impl SensorCtx {
    pub fn from_reading(key: &str, raw_value: f32, raw_unit: SensorUnit, label: String) -> Self {
        let (value, unit, min, max): (f32, &str, f32, f32) = match raw_unit {
            SensorUnit::Celsius => (raw_value, "℃", 0.0, 100.0),
            SensorUnit::Percent => (raw_value, "%", 0.0, 100.0),
            SensorUnit::Rpm => (raw_value, "RPM", 0.0, 3000.0),
            SensorUnit::Watts => (raw_value, "W", 0.0, 300.0),
            SensorUnit::Mhz => (raw_value, "MHz", 0.0, 6000.0),
            SensorUnit::Megabytes => (raw_value / 1024.0, "GB", 0.0, 64.0),
            SensorUnit::Other => {
                let lower = key.to_ascii_lowercase();
                if lower.contains("net.") || lower.contains("kbps") {
                    (raw_value, "KB/s", 0.0, 100_000.0)
                } else {
                    (raw_value, "", 0.0, 100.0)
                }
            }
        };
        let span: f32 = (max - min).max(f32::EPSILON);
        let frac = ((value - min) / span).clamp(0.0, 1.0);
        Self {
            value,
            unit: unit.to_owned(),
            label,
            min,
            max,
            frac,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CpuCtx {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temp: Option<SensorCtx>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load: Option<SensorCtx>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clock: Option<SensorCtx>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub power: Option<SensorCtx>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GpuCtx {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temp: Option<SensorCtx>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load: Option<SensorCtx>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clock: Option<SensorCtx>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub power: Option<SensorCtx>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vram: Option<SensorCtx>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RamCtx {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load: Option<SensorCtx>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub used: Option<SensorCtx>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<SensorCtx>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FanCtx {
    pub label: String,
    pub rpm: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NetCtx {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub up: Option<SensorCtx>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub down: Option<SensorCtx>,
}

/// Full data context passed to MiniJinja templates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateContext {
    pub screen: ScreenCtx,
    pub now: NowCtx,
    pub sensors: BTreeMap<String, SensorCtx>,
    pub cpu: CpuCtx,
    pub gpu: GpuCtx,
    pub ram: RamCtx,
    pub fans: Vec<FanCtx>,
    pub net: NetCtx,
    pub params: serde_json::Map<String, serde_json::Value>,
}

/// Raw reading input used to construct [`TemplateContext`].
#[derive(Debug, Clone)]
pub struct SensorInput {
    pub key: String,
    pub value: f32,
    pub unit: SensorUnit,
    pub label: String,
}

impl TemplateContext {
    pub fn build(
        screen: ScreenCtx,
        now: NowCtx,
        readings: &[SensorInput],
        params: serde_json::Map<String, serde_json::Value>,
    ) -> Self {
        let mut sensors = BTreeMap::new();
        let mut fans = Vec::new();
        for r in readings {
            if !r.value.is_finite() {
                continue;
            }
            let ctx = SensorCtx::from_reading(&r.key, r.value, r.unit, r.label.clone());
            if r.unit == SensorUnit::Rpm {
                fans.push(FanCtx {
                    label: r.label.clone(),
                    rpm: r.value,
                });
            }
            sensors.insert(r.key.clone(), ctx);
        }

        let cpu = CpuCtx {
            temp: sensors.get("system:cpu.temp").cloned(),
            load: sensors.get("system:cpu.load").cloned(),
            clock: sensors.get("system:cpu.clock").cloned(),
            power: sensors.get("system:cpu.power").cloned(),
        };
        let gpu = GpuCtx {
            temp: sensors.get("gpu0:temp").cloned(),
            load: sensors.get("gpu0:load").cloned(),
            clock: sensors.get("gpu0:clock").cloned(),
            power: sensors.get("gpu0:power").cloned(),
            vram: sensors
                .get("gpu0:vram")
                .or_else(|| sensors.get("gpu0:memory.load"))
                .cloned(),
        };
        let ram = RamCtx {
            load: sensors.get("system:ram.load").cloned(),
            used: sensors.get("system:ram.used_mb").cloned(),
            total: sensors.get("system:ram.total_mb").cloned(),
        };
        let net = NetCtx {
            up: sensors.get("system:net.up").cloned(),
            down: sensors.get("system:net.down").cloned(),
        };

        Self {
            screen,
            now,
            sensors,
            cpu,
            gpu,
            ram,
            fans,
            net,
            params,
        }
    }
}

#[cfg(feature = "engine")]
mod helpers {
    use super::{Environment, ErrorKind, MjError, NaiveDate, NaiveDateTime, NaiveTime, Value};

    fn extract_number(val: &Value) -> Option<f64> {
        if val.is_undefined() || val.is_none() {
            return None;
        }
        if let Some(n) = val.as_i64() {
            return Some(n as f64);
        }
        if let Ok(n) = f64::try_from(val.clone()) {
            return Some(n);
        }
        if let Ok(v) = val.get_attr("value") {
            if !v.is_undefined() && !v.is_none() {
                return f64::try_from(v).ok();
            }
        }
        None
    }

    fn filter_fixed(val: Value, decimals: Option<usize>) -> Value {
        if val.is_undefined() || val.is_none() {
            return Value::UNDEFINED;
        }
        let Some(num) = extract_number(&val) else {
            return val;
        };
        let n = decimals.unwrap_or(0).min(8);
        Value::from(format!("{num:.n$}"))
    }

    fn filter_int(val: Value) -> Value {
        if val.is_undefined() || val.is_none() {
            return Value::UNDEFINED;
        }
        let Some(num) = extract_number(&val) else {
            return val;
        };
        Value::from(num.round() as i64)
    }

    fn filter_pct(val: Value) -> Value {
        if val.is_undefined() || val.is_none() {
            return Value::UNDEFINED;
        }
        if let Ok(frac) = val.get_attr("frac") {
            if let Ok(f) = f64::try_from(frac) {
                return Value::from(f * 100.0);
            }
        }
        if let Some(num) = extract_number(&val) {
            return Value::from(num * 100.0);
        }
        val
    }

    fn filter_clamp(val: Value, a: f64, b: f64) -> Value {
        if val.is_undefined() || val.is_none() {
            return Value::UNDEFINED;
        }
        let Some(num) = extract_number(&val) else {
            return val;
        };
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        Value::from(num.clamp(lo, hi))
    }

    fn format_clean_value(v: &Value) -> String {
        if let Some(i) = v.as_i64() {
            return i.to_string();
        }
        if let Ok(n) = f64::try_from(v.clone()) {
            if n.is_finite() {
                let rounded = (n * 1000.0).round() / 1000.0;
                return rounded.to_string();
            }
        }
        v.to_string()
    }

    fn filter_unit(val: Value, explicit_unit: Option<String>) -> Value {
        if val.is_undefined() || val.is_none() {
            return Value::UNDEFINED;
        }
        if let Some(u) = explicit_unit {
            let s = if let Ok(v) = val.get_attr("value") {
                if !v.is_undefined() && !v.is_none() {
                    format_clean_value(&v)
                } else {
                    format_clean_value(&val)
                }
            } else {
                format_clean_value(&val)
            };
            return Value::from(format!("{s}{u}"));
        }
        if let (Ok(v), Ok(u)) = (val.get_attr("value"), val.get_attr("unit")) {
            if !v.is_undefined() && !v.is_none() {
                let u_str = if u.is_undefined() || u.is_none() {
                    String::new()
                } else {
                    u.to_string()
                };
                return Value::from(format!("{}{u_str}", format_clean_value(&v)));
            }
        }
        val
    }

    fn filter_strftime(val: Value, fmt: String) -> Result<Value, MjError> {
        if val.is_undefined() || val.is_none() {
            return Ok(Value::UNDEFINED);
        }
        let (Ok(y), Ok(m), Ok(d), Ok(hr), Ok(min), Ok(sec)) = (
            val.get_attr("year").and_then(i32::try_from),
            val.get_attr("month").and_then(u32::try_from),
            val.get_attr("day").and_then(u32::try_from),
            val.get_attr("hour").and_then(u32::try_from),
            val.get_attr("minute").and_then(u32::try_from),
            val.get_attr("second").and_then(u32::try_from),
        ) else {
            return Err(MjError::new(
                ErrorKind::InvalidOperation,
                "strftime expects a `now` object",
            ));
        };
        let Some(date) = NaiveDate::from_ymd_opt(y, m, d) else {
            return Ok(Value::from(""));
        };
        let Some(time) = NaiveTime::from_hms_opt(hr, min, sec) else {
            return Ok(Value::from(""));
        };
        let dt = NaiveDateTime::new(date, time);
        Ok(Value::from(dt.format(&fmt).to_string()))
    }

    /// Generates SVG `<path d="...">` data for a circular arc starting at 12 o'clock.
    /// The center defaults to `(r + stroke/2, r + stroke/2)` (a viewBox of exactly
    /// `(2*r + stroke)` square). When the track circle sits elsewhere (a larger viewBox), pass its
    /// center as `cx` and `cy` so the arc and the track are concentric.
    fn fn_ring(frac: f64, r: f64, stroke: f64, cx: Option<f64>, cy: Option<f64>) -> String {
        let frac = frac.clamp(0.0, 1.0);
        if frac <= 0.0001 || r <= 0.0 {
            return String::new();
        }
        let cx = cx.unwrap_or(r + stroke * 0.5);
        let cy = cy.unwrap_or(r + stroke * 0.5);
        if frac >= 0.9999 {
            let top_y = cy - r;
            let bot_y = cy + r;
            return format!(
            "M {cx:.2} {top_y:.2} A {r:.2} {r:.2} 0 1 1 {cx:.2} {bot_y:.2} A {r:.2} {r:.2} 0 1 1 {cx:.2} {top_y:.2}"
        );
        }
        let start_x = cx;
        let start_y = cy - r;
        let angle = -std::f64::consts::FRAC_PI_2 + frac * std::f64::consts::TAU;
        let end_x = cx + r * angle.cos();
        let end_y = cy + r * angle.sin();
        let large_arc = i32::from(frac > 0.5);
        format!("M {start_x:.2} {start_y:.2} A {r:.2} {r:.2} 0 {large_arc} 1 {end_x:.2} {end_y:.2}")
    }

    /// Registers the allowed filters and functions on a MiniJinja `Environment`.
    pub fn register_helpers(env: &mut Environment<'_>) {
        env.add_filter("fixed", filter_fixed);
        env.add_filter("int", filter_int);
        env.add_filter("pct", filter_pct);
        env.add_filter("clamp", filter_clamp);
        env.add_filter("unit", filter_unit);
        env.add_filter("strftime", filter_strftime);
        env.add_function("ring", fn_ring);
    }
}

#[cfg(feature = "engine")]
pub use helpers::register_helpers;
