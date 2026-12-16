use std::f64::consts::TAU;
use std::sync::Arc;
use zerorgb_core::lighting::{EffectDescriptor, EffectParams, LightingMode};
use zerorgb_core::Rgb;

use crate::signals::screen::led_regions;
use crate::signals::{
    AudioSpectrum, ColorSmoother, SignalKind, Signals, Smoother, SourceSettings, BANDS,
};

/// Everything an effect may read while rendering one frame.
#[derive(Clone, Copy)]
pub struct RenderContext<'a> {
    /// Seconds since the effect started.
    pub time: f64,
    /// Live signals; zero for any signal the effect did not declare in [`Effect::signals`].
    pub signals: &'a Signals,
    /// `(width, height)` when the zone is a row-major matrix (`width * height` LEDs).
    pub matrix: Option<(u32, u32)>,
    /// Per-LED screen position (`[x, y]`, 0..=1, x right, y down) when the zone declares them
    /// (one entry per LED).
    pub positions: Option<&'a [[f32; 2]]>,
}

/// A stateful renderer for one zone.
pub trait Effect: Send {
    /// Fill `out` (len == zone LED count).
    fn render(&mut self, ctx: &RenderContext<'_>, out: &mut [Rgb]);
    /// Signals this effect reads. The engine keeps them running only while it is active.
    fn signals(&self) -> &'static [SignalKind] {
        &[]
    }
    /// True if output never changes over time (lets the runtime skip re-sending frames).
    fn is_static(&self) -> bool {
        false
    }
    /// Capture-source choices (monitor, region, audio device) this effect wants applied while it
    /// runs. The runtime pushes them into the signal hub when the effect is created.
    fn source_settings(&self) -> Option<SourceSettings> {
        None
    }
}

/// Supplies effects beyond the built-in ones (plugin effects). Implemented by the plugin host.
pub trait EffectProvider: Send + Sync {
    /// Descriptors of every effect this provider can create.
    fn effects(&self) -> Vec<EffectDescriptor>;
    /// `None` when `id` is not one of this provider's effects.
    fn create(&self, id: &str, params: &EffectParams) -> Option<Result<Box<dyn Effect>, String>>;
}

/// Built-in effects not superseded by a provider effect, followed by the provider effects.
pub fn list_effects(providers: &[Arc<dyn EffectProvider>]) -> Vec<EffectDescriptor> {
    let extra: Vec<EffectDescriptor> = providers.iter().flat_map(|p| p.effects()).collect();
    let hidden: std::collections::HashSet<&str> = extra
        .iter()
        .filter_map(|e| e.meta.as_deref())
        .flat_map(|m| m.replaces.iter().map(String::as_str))
        .collect();
    let mut out: Vec<EffectDescriptor> = builtin_effects()
        .into_iter()
        .filter(|e| !hidden.contains(e.id.as_str()))
        .collect();
    out.extend(extra.iter().cloned());
    out
}

/// Built-in effects. IDs are part of the public API (configs, CLI, HA).
pub fn builtin_effects() -> Vec<EffectDescriptor> {
    let d = |id: &str, name: &str, color_count: u8, uses_speed: bool| EffectDescriptor {
        meta: None,
        id: id.into(),
        name: name.into(),
        color_count,
        uses_speed,
        uses_smoothness: false,
    };
    let audio = |mut e: EffectDescriptor| {
        e.uses_smoothness = true;
        e
    };
    vec![
        d("static", "Static", 1, false),
        d("breathing", "Breathing", 1, true),
        d("color_cycle", "Color Cycle", 0, true),
        d("rainbow_wave", "Rainbow Wave", 0, true),
        d("gradient_wave", "Gradient Wave", 2, true),
        d("comet", "Comet", 1, true),
        // `speed` is the sensitivity (input gain); `colors` is a low..high gradient.
        audio(d("music", "Music", 2, true)),
        // `speed` is the peak decay rate; `colors` is a low..high gradient (center..edge, or
        // bottom..top on a matrix).
        audio(d("vu_meter", "VU Meter", 2, true)),
        // Follows the screen colors; `smoothness` is the temporal smoothing.
        audio(d("screen_mirror", "Screen Mirror", 0, false)),
    ]
}

/// Build a renderer for `mode`. Unknown effect ids return `Err` with the id.
pub fn create_renderer(mode: &LightingMode) -> Result<Box<dyn Effect>, String> {
    create_renderer_with(mode, &[])
}

/// Like [`create_renderer`]; `providers` are asked first for effect ids.
pub fn create_renderer_with(
    mode: &LightingMode,
    providers: &[Arc<dyn EffectProvider>],
) -> Result<Box<dyn Effect>, String> {
    if let LightingMode::Effect { effect, params } = mode {
        for p in providers {
            if let Some(r) = p.create(effect, params) {
                return r;
            }
        }
    }
    match mode {
        LightingMode::Off => Ok(Box::new(Solid(Rgb::BLACK))),
        LightingMode::Static { color } => Ok(Box::new(Solid(*color))),
        LightingMode::Direct { colors } => Ok(Box::new(DirectColors(colors.clone()))),
        LightingMode::Effect { effect, params } => {
            let kind = match effect.as_str() {
                "static" => {
                    let c = params.colors.first().copied().unwrap_or(Rgb::WHITE);
                    return Ok(Box::new(Solid(c.scale(brightness(params)))));
                }
                "breathing" => Kind::Breathing,
                "color_cycle" => Kind::ColorCycle,
                "rainbow_wave" => Kind::RainbowWave,
                "gradient_wave" => Kind::GradientWave,
                "comet" => Kind::Comet,
                "music" => return Ok(Box::new(Music::new(params))),
                "vu_meter" => return Ok(Box::new(VuMeter::new(params))),
                "screen_mirror" => return Ok(Box::new(ScreenMirror::new(params))),
                other => return Err(other.to_owned()),
            };
            Ok(Box::new(Animated::new(kind, params)))
        }
    }
}

fn brightness(p: &EffectParams) -> f32 {
    f32::from(p.brightness.min(100)) / 100.0
}

/// Maps `speed` (0..=100) to a rate in cycles per second.
///
/// Speed 0 is frozen (rate 0). Otherwise the rate is linear from 0.05 cycles/s
/// (speed 1, one cycle per ~20 s) to 1.0 cycles/s (speed 100, one cycle per second).
/// A "cycle" is one full hue rotation, one palette loop, one breath, one wave
/// scrolling across the strip, or one comet lap.
pub fn speed_to_rate(speed: u8) -> f64 {
    if speed == 0 {
        0.0
    } else {
        0.05 + 0.95 * (f64::from(speed.min(100)) - 1.0) / 99.0
    }
}

struct Solid(Rgb);

impl Effect for Solid {
    fn render(&mut self, _ctx: &RenderContext<'_>, out: &mut [Rgb]) {
        out.fill(self.0);
    }
    fn is_static(&self) -> bool {
        true
    }
}

struct DirectColors(Vec<Rgb>);

impl Effect for DirectColors {
    fn render(&mut self, _ctx: &RenderContext<'_>, out: &mut [Rgb]) {
        for (i, o) in out.iter_mut().enumerate() {
            *o = self.0.get(i).copied().unwrap_or(Rgb::BLACK);
        }
    }
    fn is_static(&self) -> bool {
        true
    }
}

/// Spectrum bars: LEDs map to bands low..high along the zone, lit by the band level.
struct Music {
    low: Rgb,
    high: Rgb,
    gain: f32,
    brightness: f32,
    reverse: bool,
    smoother: Smoother,
}

/// Value of the 16 bands at `src` (0..=1 along the zone) when drawn on `n` outputs: averages
/// bands when there are more bands than outputs, interpolates between neighbours otherwise.
fn band_at(bands: &[f32; BANDS], src: f32, n: usize) -> f32 {
    if BANDS > n {
        let w = BANDS as f32 / n as f32;
        let a = ((src * (n - 1) as f32) * w).round() as usize;
        let lo = a.min(BANDS - 1);
        let hi = (lo + w.ceil() as usize - 1).min(BANDS - 1);
        bands[lo..=hi].iter().sum::<f32>() / (hi - lo + 1) as f32
    } else {
        let x = src * (BANDS - 1) as f32;
        let lo = x.floor() as usize;
        let hi = (lo + 1).min(BANDS - 1);
        bands[lo] + (bands[hi] - bands[lo]) * (x - lo as f32)
    }
}

impl Music {
    fn new(p: &EffectParams) -> Self {
        Self {
            low: p.colors.first().copied().unwrap_or(Rgb::new(0, 128, 255)),
            high: p.colors.get(1).copied().unwrap_or(Rgb::new(255, 0, 200)),
            // Sensitivity 0..=100 -> gain 0.25x..4x (50 = 1x).
            gain: 2.0f32.powf((f32::from(p.speed.min(100)) - 50.0) / 25.0),
            brightness: brightness(p),
            reverse: p.reverse,
            smoother: Smoother::new(p.smoothness),
        }
    }
}

impl Effect for Music {
    fn render(&mut self, ctx: &RenderContext<'_>, out: &mut [Rgb]) {
        let n = out.len();
        let s = &self.smoother.push(&ctx.signals.audio);
        for (i, o) in out.iter_mut().enumerate() {
            let pos = if n > 1 {
                i as f32 / (n - 1) as f32
            } else {
                0.0
            };
            let v = if n == 1 {
                s.level
            } else {
                let src = if self.reverse { 1.0 - pos } else { pos };
                band_at(&s.bands, src, n)
            };
            let lit = (v * self.gain).clamp(0.0, 1.0);
            *o = self.low.lerp(self.high, pos).scale(lit * self.brightness);
        }
    }

    fn signals(&self) -> &'static [SignalKind] {
        &[SignalKind::AudioSpectrum]
    }
}

/// Level bar with a slowly falling peak marker. Linear zones: mirrored from the center.
/// Matrix zones: one bar per column (each fed by the spectrum band at that column), growing
/// bottom to top. The gradient runs from `low` (center / bottom) to `high` (edge / top).
///
/// Mirrored-bar and peak-hold ideas follow the VU-style audio effects of Skydimo /
/// OpenRGBEffectsPlugin (GPL-2.0-or-later); this implementation is original.
struct VuMeter {
    low: Rgb,
    high: Rgb,
    brightness: f32,
    reverse: bool,
    /// Peak fall rate in full-scale units per second.
    decay: f32,
    smoother: Smoother,
    peak: f32,
    col_peaks: Vec<f32>,
    last_time: Option<f64>,
}

impl VuMeter {
    fn new(p: &EffectParams) -> Self {
        Self {
            low: p.colors.first().copied().unwrap_or(Rgb::new(0, 255, 80)),
            high: p.colors.get(1).copied().unwrap_or(Rgb::new(255, 40, 0)),
            brightness: brightness(p),
            reverse: p.reverse,
            // speed 0..=100 -> 0.1..2.0 per second (a full-scale peak takes 10 s .. 0.5 s).
            decay: 0.1 + 1.9 * f32::from(p.speed.min(100)) / 100.0,
            smoother: Smoother::new(p.smoothness),
            peak: 0.0,
            col_peaks: Vec::new(),
            last_time: None,
        }
    }

    /// Brightness 0..=1 of a cell covering `[a, b]` of full scale for a bar at `level`, and
    /// whether the peak marker sits in it.
    fn cell(level: f32, peak: f32, a: f32, b: f32) -> (f32, bool) {
        let cover = ((level - a) / (b - a).max(1e-6)).clamp(0.0, 1.0);
        let marker = peak > 0.001 && peak >= a && (peak < b || (b >= 1.0 - 1e-6));
        (cover, marker)
    }

    fn paint(&self, at: f32, cover: f32, marker: bool) -> Rgb {
        let lit = if marker { 1.0 } else { cover };
        self.low.lerp(self.high, at).scale(lit * self.brightness)
    }
}

/// Peak hold with linear fall.
fn fall(peak: f32, level: f32, decay: f32, dt: f32) -> f32 {
    level.max(peak - decay * dt).clamp(0.0, 1.0)
}

impl Effect for VuMeter {
    fn render(&mut self, ctx: &RenderContext<'_>, out: &mut [Rgb]) {
        let dt = self
            .last_time
            .map_or(0.0, |t| (ctx.time - t).clamp(0.0, 1.0) as f32);
        self.last_time = Some(ctx.time);
        let s = self.smoother.push(&ctx.signals.audio);
        let n = out.len();
        if n == 0 {
            return;
        }
        match ctx.matrix {
            Some((w, h)) if w > 0 && h > 0 && w as usize * h as usize == n => {
                self.render_matrix(&s, w as usize, h as usize, dt, out);
            }
            _ => self.render_linear(&s, dt, out),
        }
    }

    fn signals(&self) -> &'static [SignalKind] {
        &[SignalKind::AudioSpectrum]
    }
}

impl VuMeter {
    fn render_linear(&mut self, s: &AudioSpectrum, dt: f32, out: &mut [Rgb]) {
        let n = out.len();
        let level = s.level.clamp(0.0, 1.0);
        self.peak = fall(self.peak, level, self.decay, dt);
        if n == 1 {
            out[0] = self.paint(level, level, self.peak > level);
            return;
        }
        let center = (n - 1) as f32 / 2.0;
        let half = n as f32 / 2.0;
        for (i, o) in out.iter_mut().enumerate() {
            let dist = (i as f32 - center).abs();
            let (mut a, mut b) = (((dist - 0.5) / half).max(0.0), (dist + 0.5) / half);
            if self.reverse {
                (a, b) = (1.0 - b.min(1.0), 1.0 - a);
            }
            let (cover, marker) = Self::cell(level, self.peak, a, b.min(1.0));
            *o = self.paint(f32::midpoint(a, b.min(1.0)), cover, marker);
        }
    }

    fn render_matrix(&mut self, s: &AudioSpectrum, w: usize, h: usize, dt: f32, out: &mut [Rgb]) {
        self.col_peaks.resize(w, 0.0);
        for x in 0..w {
            let pos = if w > 1 {
                x as f32 / (w - 1) as f32
            } else {
                0.0
            };
            let src = if self.reverse { 1.0 - pos } else { pos };
            let level = if w == 1 {
                s.level
            } else {
                band_at(&s.bands, src, w)
            }
            .clamp(0.0, 1.0);
            let peak = fall(self.col_peaks[x], level, self.decay, dt);
            self.col_peaks[x] = peak;
            for y in 0..h {
                // Row 0 is the top of the matrix.
                let from_bottom = h - 1 - y;
                let a = from_bottom as f32 / h as f32;
                let b = (from_bottom + 1) as f32 / h as f32;
                let (cover, marker) = Self::cell(level, peak, a, b);
                out[y * w + x] = self.paint(f32::midpoint(a, b), cover, marker);
            }
        }
    }
}

/// Ambient lighting from the screen. Each LED of a zone that declares `positions` shows the
/// average of the screen region next to it (a strip pulled inward from its nearest edge, see
/// [`led_regions`]); zones without positions show the whole-screen average on every LED.
/// Colors are averaged over `smoothness` frames, then scaled by `brightness`.
struct ScreenMirror {
    brightness: f32,
    smoother: ColorSmoother,
    regions: Vec<[f32; 4]>,
    raw: Vec<Rgb>,
}

impl ScreenMirror {
    fn new(p: &EffectParams) -> Self {
        Self {
            brightness: brightness(p),
            smoother: ColorSmoother::new(p.smoothness),
            regions: Vec::new(),
            raw: Vec::new(),
        }
    }
}

impl Effect for ScreenMirror {
    fn render(&mut self, ctx: &RenderContext<'_>, out: &mut [Rgb]) {
        let n = out.len();
        let grid = &ctx.signals.screen;
        self.raw.clear();
        match ctx.positions.filter(|p| p.len() == n) {
            Some(positions) => {
                if self.regions.len() != n {
                    self.regions = led_regions(positions);
                }
                self.raw.extend(
                    self.regions
                        .iter()
                        .map(|r| grid.region(r[0], r[1], r[2], r[3])),
                );
            }
            None => self.raw.resize(n, grid.average()),
        }
        self.smoother.push(&self.raw, out);
        for o in out.iter_mut() {
            *o = o.scale(self.brightness);
        }
    }

    fn signals(&self) -> &'static [SignalKind] {
        &[SignalKind::ScreenGrid]
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Breathing,
    ColorCycle,
    RainbowWave,
    GradientWave,
    Comet,
}

struct Animated {
    kind: Kind,
    palette: Vec<Rgb>,
    custom_palette: bool,
    rate: f64,
    brightness: f32,
    reverse: bool,
}

impl Animated {
    fn new(kind: Kind, p: &EffectParams) -> Self {
        let custom_palette = !p.colors.is_empty();
        let palette = if custom_palette {
            p.colors.clone()
        } else {
            match kind {
                Kind::Breathing => vec![Rgb::WHITE],
                Kind::GradientWave => vec![Rgb::new(0, 128, 255), Rgb::new(255, 0, 200)],
                Kind::Comet => vec![Rgb::new(0, 200, 255)],
                Kind::ColorCycle | Kind::RainbowWave => Vec::new(),
            }
        };
        Self {
            kind,
            palette,
            custom_palette,
            rate: speed_to_rate(p.speed),
            brightness: brightness(p),
            reverse: p.reverse,
        }
    }

    /// Cyclic palette sample, `x` is wrapped into 0..1.
    fn sample(&self, x: f64) -> Rgb {
        let n = self.palette.len();
        match n {
            0 => Rgb::BLACK,
            1 => self.palette[0],
            _ => {
                let pos = x.rem_euclid(1.0) * n as f64;
                let i = (pos.floor() as usize).min(n - 1);
                let frac = (pos - i as f64) as f32;
                self.palette[i].lerp(self.palette[(i + 1) % n], frac)
            }
        }
    }
}

impl Effect for Animated {
    fn render(&mut self, ctx: &RenderContext<'_>, out: &mut [Rgb]) {
        let t = ctx.time;
        let n = out.len();
        if n == 0 {
            return;
        }
        let dir = if self.reverse { -1.0 } else { 1.0 };
        let phase = t.max(0.0) * self.rate;
        match self.kind {
            Kind::Breathing => {
                let level = (0.5 - 0.5 * (TAU * phase).cos()) as f32;
                let idx = (phase.floor() as usize) % self.palette.len();
                out.fill(self.palette[idx].scale(level));
            }
            Kind::ColorCycle => {
                let c = if self.custom_palette {
                    self.sample(phase * dir)
                } else {
                    Rgb::from_hsv((phase * dir * 360.0) as f32, 1.0, 1.0)
                };
                out.fill(c);
            }
            Kind::RainbowWave => {
                for (i, o) in out.iter_mut().enumerate() {
                    let x = i as f64 / n as f64 - phase * dir;
                    *o = Rgb::from_hsv((x.rem_euclid(1.0) * 360.0) as f32, 1.0, 1.0);
                }
            }
            Kind::GradientWave => {
                for (i, o) in out.iter_mut().enumerate() {
                    *o = self.sample(i as f64 / n as f64 - phase * dir);
                }
            }
            Kind::Comet => {
                let nf = n as f64;
                let head = (phase * dir * nf).rem_euclid(nf);
                let tail = (nf / 3.0).max(3.0).min(nf);
                let color = self.palette[0];
                for (i, o) in out.iter_mut().enumerate() {
                    // Distance behind the head, measured against the travel direction.
                    let behind = if self.reverse {
                        i as f64 - head
                    } else {
                        head - i as f64
                    };
                    let d = behind.rem_euclid(nf);
                    *o = if d < tail {
                        let f = 1.0 - d / tail;
                        color.scale((f * f) as f32)
                    } else {
                        Rgb::BLACK
                    };
                }
            }
        }
        if self.brightness < 1.0 {
            for o in out.iter_mut() {
                *o = o.scale(self.brightness);
            }
        }
    }

    fn is_static(&self) -> bool {
        self.rate == 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eff(id: &str, p: EffectParams) -> LightingMode {
        LightingMode::Effect {
            effect: id.into(),
            params: p,
        }
    }

    fn render(mode: &LightingMode, t: f64, n: usize) -> Vec<Rgb> {
        let mut r = create_renderer(mode).unwrap();
        let mut out = vec![Rgb::new(1, 2, 3); n];
        let signals = Signals::default();
        r.render(
            &RenderContext {
                time: t,
                signals: &signals,
                matrix: None,
                positions: None,
            },
            &mut out,
        );
        out
    }

    #[test]
    fn descriptors_cover_all_ids() {
        for d in builtin_effects() {
            assert!(
                create_renderer(&eff(&d.id, EffectParams::default())).is_ok(),
                "{}",
                d.id
            );
        }
        assert_eq!(builtin_effects().len(), 9);
    }

    #[test]
    fn unknown_effect_errors() {
        assert_eq!(
            create_renderer(&eff("nope", EffectParams::default())).err(),
            Some("nope".into())
        );
    }

    #[test]
    fn off_static_direct() {
        assert_eq!(render(&LightingMode::Off, 1.0, 3), vec![Rgb::BLACK; 3]);
        let c = Rgb::new(10, 20, 30);
        let m = LightingMode::Static { color: c };
        assert_eq!(render(&m, 1.0, 2), vec![c; 2]);
        assert!(create_renderer(&m).unwrap().is_static());
        let d = LightingMode::Direct {
            colors: vec![c, Rgb::WHITE, c],
        };
        assert!(create_renderer(&d).unwrap().is_static());
        assert_eq!(render(&d, 0.0, 2), vec![c, Rgb::WHITE]);
        assert_eq!(render(&d, 0.0, 4), vec![c, Rgb::WHITE, c, Rgb::BLACK]);
    }

    #[test]
    fn static_effect_uses_palette_and_brightness() {
        assert_eq!(
            render(&eff("static", EffectParams::default()), 0.0, 1),
            vec![Rgb::WHITE]
        );
        let p = EffectParams {
            smoothness: 8,
            colors: vec![Rgb::new(200, 100, 0)],
            brightness: 50,
            ..Default::default()
        };
        let m = eff("static", p);
        assert_eq!(render(&m, 0.0, 1), vec![Rgb::new(100, 50, 0)]);
        assert!(create_renderer(&m).unwrap().is_static());
    }

    #[test]
    fn empty_and_single_led_do_not_panic() {
        for d in builtin_effects() {
            for n in [0, 1] {
                let m = eff(&d.id, EffectParams::default());
                assert_eq!(render(&m, 3.3, n).len(), n);
            }
        }
    }

    #[test]
    fn deterministic() {
        for d in builtin_effects() {
            let m = eff(&d.id, EffectParams::default());
            assert_eq!(render(&m, 2.7, 16), render(&m, 2.7, 16));
        }
    }

    #[test]
    fn speed_mapping() {
        assert_eq!(speed_to_rate(0), 0.0);
        assert!((speed_to_rate(1) - 0.05).abs() < 1e-9);
        assert!((speed_to_rate(100) - 1.0).abs() < 1e-9);
        assert!(speed_to_rate(50) > speed_to_rate(10));
    }

    #[test]
    fn speed_zero_is_frozen() {
        let p = EffectParams {
            smoothness: 8,
            speed: 0,
            ..Default::default()
        };
        let m = eff("rainbow_wave", p);
        assert_eq!(render(&m, 0.0, 8), render(&m, 100.0, 8));
        assert!(create_renderer(&m).unwrap().is_static());
        assert!(
            !create_renderer(&eff("rainbow_wave", EffectParams::default()))
                .unwrap()
                .is_static()
        );
    }

    #[test]
    fn brightness_zero_is_black() {
        let p = EffectParams {
            smoothness: 8,
            brightness: 0,
            ..Default::default()
        };
        for d in builtin_effects() {
            let out = render(&eff(&d.id, p.clone()), 0.4, 8);
            assert!(out.iter().all(|c| *c == Rgb::BLACK), "{}", d.id);
        }
    }

    #[test]
    fn rainbow_starts_red_and_reverse_flips() {
        let fwd = render(&eff("rainbow_wave", EffectParams::default()), 0.0, 6);
        assert_eq!(fwd[0], Rgb::new(255, 0, 0));
        let p = EffectParams {
            smoothness: 8,
            reverse: true,
            ..Default::default()
        };
        let a = render(&eff("rainbow_wave", EffectParams::default()), 0.5, 12);
        let b = render(&eff("rainbow_wave", p), 0.5, 12);
        assert_ne!(a, b);
    }

    #[test]
    fn breathing_pulses() {
        let p = EffectParams {
            smoothness: 8,
            speed: 100,
            ..Default::default()
        };
        let m = eff("breathing", p);
        assert_eq!(render(&m, 0.0, 2), vec![Rgb::BLACK; 2]);
        assert_eq!(render(&m, 0.5, 2), vec![Rgb::WHITE; 2]);
    }

    #[test]
    fn color_cycle_uniform_and_moves() {
        let m = eff("color_cycle", EffectParams::default());
        let a = render(&m, 0.0, 5);
        assert!(a.iter().all(|c| *c == a[0]));
        assert_ne!(a, render(&m, 3.0, 5));
    }

    #[test]
    fn gradient_scrolls() {
        let m = eff("gradient_wave", EffectParams::default());
        assert_ne!(render(&m, 0.0, 10), render(&m, 1.0, 10));
        let p = EffectParams {
            smoothness: 8,
            colors: vec![Rgb::new(255, 0, 0), Rgb::new(0, 0, 255)],
            ..Default::default()
        };
        let out = render(&eff("gradient_wave", p), 0.0, 4);
        assert_eq!(out[0], Rgb::new(255, 0, 0));
    }

    #[test]
    fn comet_head_and_tail() {
        let p = EffectParams {
            smoothness: 8,
            speed: 0,
            colors: vec![Rgb::new(255, 0, 0)],
            ..Default::default()
        };
        let out = render(&eff("comet", p.clone()), 0.0, 12);
        assert_eq!(out[0], Rgb::new(255, 0, 0));
        // Tail trails behind the head (wraps to the end of the strip).
        assert!(out[11].r > 0 && out[11].r < 255);
        assert_eq!(out[5], Rgb::BLACK);
        // Moves over time.
        let p2 = EffectParams { speed: 100, ..p };
        let m = eff("comet", p2);
        assert_ne!(render(&m, 0.0, 12), render(&m, 0.25, 12));
    }

    fn render_with(mode: &LightingMode, signals: &Signals, n: usize) -> Vec<Rgb> {
        let mut r = create_renderer(mode).unwrap();
        let mut out = vec![Rgb::BLACK; n];
        r.render(
            &RenderContext {
                time: 0.0,
                signals,
                matrix: None,
                positions: None,
            },
            &mut out,
        );
        out
    }

    #[test]
    fn music_declares_audio_and_others_do_not() {
        let m = eff("music", EffectParams::default());
        assert_eq!(
            create_renderer(&m).unwrap().signals(),
            &[SignalKind::AudioSpectrum]
        );
        assert!(!create_renderer(&m).unwrap().is_static());
        for d in builtin_effects()
            .iter()
            .filter(|d| !matches!(d.id.as_str(), "music" | "vu_meter" | "screen_mirror"))
        {
            let r = create_renderer(&eff(&d.id, EffectParams::default())).unwrap();
            assert!(r.signals().is_empty(), "{}", d.id);
        }
    }

    #[test]
    fn music_silent_is_black_and_reacts_to_bands() {
        let m = eff("music", EffectParams::default());
        assert_eq!(render_with(&m, &Signals::default(), 8), vec![Rgb::BLACK; 8]);
        let mut sig = Signals::default();
        sig.audio.bands[0] = 1.0;
        let out = render_with(&m, &sig, 16);
        assert_ne!(out[0], Rgb::BLACK);
        assert_eq!(out[15], Rgb::BLACK);
        // Reverse puts the low band at the far end.
        let rev = eff(
            "music",
            EffectParams {
                smoothness: 8,
                reverse: true,
                ..Default::default()
            },
        );
        let out = render_with(&rev, &sig, 16);
        assert_eq!(out[0], Rgb::BLACK);
        assert_ne!(out[15], Rgb::BLACK);
    }

    #[test]
    fn music_more_leds_and_fewer_leds_than_bands() {
        let mut sig = Signals::default();
        sig.audio.bands = [1.0; BANDS];
        for n in [2, 5, 16, 40] {
            let out = render_with(&eff("music", EffectParams::default()), &sig, n);
            assert!(out.iter().all(|c| *c != Rgb::BLACK), "n={n}");
        }
    }

    #[test]
    fn music_sensitivity_scales_output() {
        let mut sig = Signals::default();
        sig.audio.bands = [0.2; BANDS];
        sig.audio.level = 0.2;
        let lum = |speed| {
            let p = EffectParams {
                smoothness: 8,
                speed,
                colors: vec![Rgb::WHITE, Rgb::WHITE],
                ..Default::default()
            };
            render_with(&eff("music", p), &sig, 4)[0].r
        };
        assert!(lum(100) > lum(50) && lum(50) > lum(0));
    }

    #[test]
    fn music_single_led_uses_level() {
        let mut sig = Signals::default();
        sig.audio.level = 1.0;
        let out = render_with(&eff("music", EffectParams::default()), &sig, 1);
        assert_ne!(out[0], Rgb::BLACK);
    }

    fn audio_with(level: f32, bands: [f32; BANDS]) -> Signals {
        let mut sig = Signals::default();
        sig.audio.level = level;
        sig.audio.bands = bands;
        sig
    }

    fn at(
        r: &mut dyn Effect,
        t: f64,
        sig: &Signals,
        matrix: Option<(u32, u32)>,
        n: usize,
    ) -> Vec<Rgb> {
        let mut out = vec![Rgb::BLACK; n];
        r.render(
            &RenderContext {
                time: t,
                signals: sig,
                matrix,
                positions: None,
            },
            &mut out,
        );
        out
    }

    fn lit(out: &[Rgb]) -> Vec<bool> {
        out.iter().map(|c| *c != Rgb::BLACK).collect()
    }

    #[test]
    fn smoothness_is_per_effect() {
        let p = |smoothness| EffectParams {
            smoothness,
            colors: vec![Rgb::WHITE, Rgb::WHITE],
            ..Default::default()
        };
        let mut raw = create_renderer(&eff("music", p(1))).unwrap();
        let mut slow = create_renderer(&eff("music", p(8))).unwrap();
        let loud = audio_with(1.0, [1.0; BANDS]);
        let quiet = Signals::default();
        // Interleave both effects over the same frames: each keeps its own history.
        for _ in 0..8 {
            at(&mut *raw, 0.0, &loud, None, 4);
            at(&mut *slow, 0.0, &loud, None, 4);
        }
        let raw_out = at(&mut *raw, 0.0, &quiet, None, 4)[0];
        let slow_out = at(&mut *slow, 0.0, &quiet, None, 4)[0];
        assert_eq!(raw_out, Rgb::BLACK);
        assert!(slow_out.r > 150, "{slow_out:?}");
        // A fresh smoothness-1 effect is not influenced by the slow one's history.
        let mut other = create_renderer(&eff("music", p(1))).unwrap();
        assert_eq!(at(&mut *other, 0.0, &quiet, None, 4)[0], Rgb::BLACK);
    }

    #[test]
    fn vu_declares_audio_and_is_silent_when_quiet() {
        let m = eff("vu_meter", EffectParams::default());
        let mut r = create_renderer(&m).unwrap();
        assert_eq!(r.signals(), &[SignalKind::AudioSpectrum]);
        assert_eq!(
            at(&mut *r, 0.0, &Signals::default(), None, 9),
            vec![Rgb::BLACK; 9]
        );
    }

    #[test]
    fn vu_linear_is_mirrored_from_center() {
        let p = EffectParams {
            smoothness: 1,
            ..Default::default()
        };
        let mut r = create_renderer(&eff("vu_meter", p)).unwrap();
        let out = at(&mut *r, 0.0, &audio_with(0.5, [0.0; BANDS]), None, 21);
        let l = lit(&out);
        assert!(l[10] && l[9] && l[11]);
        assert!(!l[0] && !l[20]);
        for i in 0..21 {
            assert_eq!(out[i], out[20 - i], "{i}");
        }
        // Louder -> more LEDs.
        let mut r2 = create_renderer(&eff(
            "vu_meter",
            EffectParams {
                smoothness: 1,
                ..Default::default()
            },
        ))
        .unwrap();
        let more = lit(&at(&mut *r2, 0.0, &audio_with(1.0, [0.0; BANDS]), None, 21));
        assert!(more.iter().filter(|b| **b).count() > l.iter().filter(|b| **b).count());
    }

    #[test]
    fn vu_peak_decays_with_speed() {
        // Count lit LEDs after the level drops to zero for 0.5 s.
        let after = |speed: u8| {
            let p = EffectParams {
                speed,
                smoothness: 1,
                ..Default::default()
            };
            let mut r = create_renderer(&eff("vu_meter", p)).unwrap();
            at(&mut *r, 0.0, &audio_with(1.0, [0.0; BANDS]), None, 41);
            let held = lit(&at(&mut *r, 0.01, &Signals::default(), None, 41));
            assert!(
                held[0] && held[40],
                "peak marker holds right after the drop"
            );
            let out = lit(&at(&mut *r, 0.51, &Signals::default(), None, 41));
            out.iter().position(|b| *b)
        };
        // Slow decay: the marker is still near the edge; fast decay: it has moved inward
        // (or is gone entirely, which counts as further).
        let slow = after(0).expect("slow peak still visible");
        let fast = after(100).unwrap_or(usize::MAX);
        assert!(slow <= 3, "{slow}");
        assert!(fast > slow);
    }

    #[test]
    fn vu_peak_disappears_eventually() {
        let p = EffectParams {
            speed: 100,
            smoothness: 1,
            ..Default::default()
        };
        let mut r = create_renderer(&eff("vu_meter", p)).unwrap();
        at(&mut *r, 0.0, &audio_with(1.0, [0.0; BANDS]), None, 11);
        let out = at(&mut *r, 1.0, &Signals::default(), None, 11);
        assert_eq!(out, vec![Rgb::BLACK; 11]);
    }

    #[test]
    fn vu_matrix_draws_columns_bottom_to_top() {
        let p = EffectParams {
            smoothness: 1,
            ..Default::default()
        };
        let mut r = create_renderer(&eff("vu_meter", p)).unwrap();
        let mut bands = [0.0; BANDS];
        bands[..4].fill(1.0);
        bands[BANDS - 4..].fill(0.5);
        let (w, h) = (4usize, 8usize);
        let out = at(
            &mut *r,
            0.0,
            &audio_with(0.0, bands),
            Some((w as u32, h as u32)),
            w * h,
        );
        let col = |x: usize| {
            (0..h)
                .map(|y| out[y * w + x] != Rgb::BLACK)
                .collect::<Vec<_>>()
        };
        // Column 0 (low band) is full, column 3 (high band) is half, filled from the bottom.
        assert!(col(0).iter().all(|b| *b));
        let c3 = col(3);
        // Rows 4..8 are the bar; row 3 holds the peak marker at the bar top.
        assert!(c3[7] && c3[4] && !c3[2] && !c3[0], "{c3:?}");
        // A matrix that does not match the LED count falls back to linear.
        let lin = at(
            &mut *create_renderer(&eff("vu_meter", EffectParams::default())).unwrap(),
            0.0,
            &audio_with(1.0, [0.0; BANDS]),
            Some((3, 3)),
            10,
        );
        assert_eq!(lin[0], lin[9]);
    }

    /// Signals whose screen is red on the left half and blue on the right half.
    fn split_screen() -> Signals {
        use crate::signals::{GRID_COLS, GRID_ROWS};
        let mut sig = Signals::default();
        for y in 0..GRID_ROWS {
            for x in 0..GRID_COLS {
                sig.screen.cells[y * GRID_COLS + x] = if x < GRID_COLS / 2 {
                    [255, 0, 0]
                } else {
                    [0, 0, 255]
                };
            }
        }
        sig
    }

    fn render_screen(
        params: EffectParams,
        sig: &Signals,
        positions: Option<&[[f32; 2]]>,
        n: usize,
    ) -> Vec<Rgb> {
        let mut r = create_renderer(&eff("screen_mirror", params)).unwrap();
        let mut out = vec![Rgb::BLACK; n];
        r.render(
            &RenderContext {
                time: 0.0,
                signals: sig,
                matrix: None,
                positions,
            },
            &mut out,
        );
        out
    }

    #[test]
    fn screen_mirror_declares_the_screen_signal() {
        let r = create_renderer(&eff("screen_mirror", EffectParams::default())).unwrap();
        assert_eq!(r.signals(), &[SignalKind::ScreenGrid]);
        assert!(!r.is_static());
        let d = builtin_effects()
            .into_iter()
            .find(|d| d.id == "screen_mirror")
            .unwrap();
        assert!(d.uses_smoothness && !d.uses_speed && d.color_count == 0);
    }

    #[test]
    fn screen_mirror_without_positions_shows_the_average() {
        let p = EffectParams {
            smoothness: 1,
            ..Default::default()
        };
        let out = render_screen(p.clone(), &split_screen(), None, 5);
        assert_eq!(out, vec![Rgb::new(128, 0, 128); 5]);
        // No screen signal (nothing captured) is black.
        assert_eq!(
            render_screen(p, &Signals::default(), None, 3),
            vec![Rgb::BLACK; 3]
        );
    }

    #[test]
    fn screen_mirror_left_leds_follow_the_left_half() {
        // Four LEDs down the left edge, four down the right, top to bottom.
        let mut pos = Vec::new();
        for i in 0..4 {
            pos.push([0.0, (i as f32 + 0.5) / 4.0]);
        }
        for i in 0..4 {
            pos.push([1.0, (i as f32 + 0.5) / 4.0]);
        }
        let p = EffectParams {
            smoothness: 1,
            ..Default::default()
        };
        let out = render_screen(p, &split_screen(), Some(&pos), 8);
        assert!(
            out[..4].iter().all(|c| *c == Rgb::new(255, 0, 0)),
            "{out:?}"
        );
        assert!(
            out[4..].iter().all(|c| *c == Rgb::new(0, 0, 255)),
            "{out:?}"
        );
    }

    #[test]
    fn screen_mirror_brightness_and_mismatched_positions() {
        let p = EffectParams {
            smoothness: 1,
            brightness: 50,
            ..Default::default()
        };
        let out = render_screen(p.clone(), &split_screen(), Some(&[[0.0, 0.5]]), 1);
        assert_eq!(out[0], Rgb::new(128, 0, 0));
        // Positions that do not match the LED count are ignored (whole-screen average).
        let out = render_screen(p, &split_screen(), Some(&[[0.0, 0.5]]), 2);
        assert_eq!(out, vec![Rgb::new(64, 0, 64); 2]);
    }

    #[test]
    fn screen_mirror_smooths_over_frames() {
        let mut r = create_renderer(&eff(
            "screen_mirror",
            EffectParams {
                smoothness: 2,
                ..Default::default()
            },
        ))
        .unwrap();
        let (on, off) = (split_screen(), Signals::default());
        let frame = |r: &mut dyn Effect, s: &Signals| at(r, 0.0, s, None, 1)[0];
        assert_eq!(frame(&mut *r, &on), Rgb::new(128, 0, 128));
        // Screen goes black: the previous frame still contributes half.
        assert_eq!(frame(&mut *r, &off), Rgb::new(64, 0, 64));
        assert_eq!(frame(&mut *r, &off), Rgb::BLACK);
    }
}
