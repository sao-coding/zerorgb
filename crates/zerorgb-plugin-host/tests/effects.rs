//! Effect plugins (`plugins/effects`): every ported effect loads and runs, and a few are checked
//! against synthetic signals.

use std::path::PathBuf;
use zerorgb_core::lighting::EffectParams;
use zerorgb_core::Rgb;
use zerorgb_engine::effects::{Effect, RenderContext};
use zerorgb_engine::signals::{AudioSpectrum, ScreenGrid, Signals, BINS, GRID_COLS};
use zerorgb_plugin_host::effect::{load_effect_plugins, EffectRegistry};

fn effects_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins/effects")
}

fn registry() -> EffectRegistry {
    let reg = load_effect_plugins(&[effects_dir()]);
    assert!(reg.errors.is_empty(), "load errors: {:?}", reg.errors);
    reg
}

/// Skydimo SK0134 (perimeter3, 15 + 41 + 15), positions as the serial plugin reports them.
fn sk0134() -> Vec<[f32; 2]> {
    // Same layout as plugins/skydimo-serial (perimeter3, 15 + 41 + 15): right side bottom to
    // top, top edge right to left, left side top to bottom, at cell centers.
    let mut v = Vec::new();
    for i in 0..15 {
        v.push([1.0, 1.0 - (i as f32 + 0.5) / 15.0]);
    }
    for i in 0..41 {
        v.push([1.0 - (i as f32 + 0.5) / 41.0, 0.0]);
    }
    for i in 0..15 {
        v.push([0.0, (i as f32 + 0.5) / 15.0]);
    }
    v
}

enum Zone {
    Strip71(Vec<[f32; 2]>),
    Matrix10x6,
}

impl Zone {
    fn leds(&self) -> usize {
        match self {
            Zone::Strip71(p) => p.len(),
            Zone::Matrix10x6 => 60,
        }
    }
}

fn run(
    reg: &EffectRegistry,
    id: &str,
    params: &EffectParams,
    zone: &Zone,
    signals: &Signals,
    frames: usize,
) -> Vec<Vec<Rgb>> {
    let mut fx = reg
        .get(&format!("fx.{id}"))
        .unwrap_or_else(|| panic!("effect {id} not found"))
        .instantiate(params)
        .unwrap_or_else(|e| panic!("effect {id}: {e}"));
    let mut frames_out = Vec::new();
    for f in 0..frames {
        let ctx = RenderContext {
            time: 1.0 + f as f64 / 60.0,
            signals,
            matrix: matches!(zone, Zone::Matrix10x6).then_some((10, 6)),
            positions: match zone {
                Zone::Strip71(p) => Some(p.as_slice()),
                Zone::Matrix10x6 => None,
            },
        };
        let mut out = vec![Rgb::BLACK; zone.leds()];
        fx.render(&ctx, &mut out);
        assert_eq!(fx.last_error(), None, "effect {id} frame {f}");
        frames_out.push(out);
    }
    frames_out
}

fn lit(frame: &[Rgb]) -> usize {
    frame
        .iter()
        .filter(|c| c.r > 0 || c.g > 0 || c.b > 0)
        .count()
}

fn zones() -> Vec<Zone> {
    vec![Zone::Strip71(sk0134()), Zone::Matrix10x6]
}

#[test]
fn every_effect_loads_and_ticks_without_lua_errors() {
    let reg = registry();
    assert_eq!(reg.plugins.len(), 58);
    let mut audio = AudioSpectrum::default();
    for (i, b) in audio.bins.iter_mut().enumerate() {
        *b = ((i as f32 * 0.37).sin() * 0.5 + 0.5) * (1.0 - i as f32 / BINS as f32);
    }
    audio.amplitude = 0.6;
    audio.level = 0.4;
    let mut screen = ScreenGrid::default();
    for (i, c) in screen.cells.iter_mut().enumerate() {
        *c = [(i % GRID_COLS * 4) as u8, (i / GRID_COLS * 7) as u8, 128];
    }
    let sig = Signals { audio, screen };
    for p in &reg.plugins {
        for zone in zones() {
            // Defaults, from the spec, through the same path the app uses.
            let frames = run(&reg, &p.id, &EffectParams::default(), &zone, &sig, 40);
            assert_eq!(frames.len(), 40, "{}", p.id);
        }
    }
}

#[test]
fn effect_names_and_labels_are_localized() {
    let reg = registry();
    let meta = |id: &str| {
        reg.get(&format!("fx.{id}"))
            .unwrap()
            .descriptor
            .meta
            .clone()
            .unwrap()
    };
    let comet = meta("Comet");
    assert_eq!(comet.names["zh-TW"], "彗星");
    assert_eq!(comet.names["zh-CN"], "彗星");
    assert_eq!(comet.names["en"], "Comet");
    assert_eq!(comet.params[0].label["zh-TW"], "速度");
    assert_eq!(comet.params[0].group.as_ref().unwrap()["zh-TW"], "動畫");
    assert_eq!(comet.params[2].options[0].label["zh-TW"], "彩虹");
    // Every effect has a Traditional Chinese name, description and category.
    for p in &reg.plugins {
        let m = p.descriptor.meta.as_ref().unwrap();
        for (what, map) in [
            ("name", &m.names),
            ("description", &m.descriptions),
            ("category", &m.categories),
        ] {
            assert!(map.contains_key("zh-TW"), "{} lacks a zh-TW {what}", p.id);
        }
    }
}

fn params_with(pairs: &[(&str, serde_json::Value)]) -> EffectParams {
    let mut p = EffectParams::default();
    for (k, v) in pairs {
        p.values.insert((*k).to_owned(), v.clone());
    }
    p
}

fn loud_signals() -> Signals {
    let mut audio = AudioSpectrum::default();
    for (i, b) in audio.bins.iter_mut().enumerate() {
        *b = (0.9 - i as f32 / 120.0).max(0.05);
    }
    audio.amplitude = 0.8;
    audio.level = 0.6;
    Signals {
        audio,
        screen: ScreenGrid::default(),
    }
}

/// Every mode of the three V1-style effects draws something on both zone kinds, and the modes
/// look different from one another.
#[test]
fn v1_style_modes_draw_and_differ() {
    let reg = registry();
    let loud = loud_signals();
    for (id, modes, sig) in [
        ("ColorfulV1", 8, &Signals::default()),
        ("MarqueeV1", 7, &Signals::default()),
        ("MusicV1", 8, &loud),
    ] {
        for zone in zones() {
            let mut seen: Vec<Vec<Vec<Rgb>>> = Vec::new();
            for mode in 1..=modes {
                let params = params_with(&[("mode", serde_json::json!(mode))]);
                let a = run(&reg, id, &params, &zone, sig, 90);
                let b = run(&reg, id, &params, &zone, sig, 90);
                assert_eq!(a, b, "{id} mode {mode} is not deterministic");
                assert!(
                    a.iter().any(|f| lit(f) > 0),
                    "{id} mode {mode} never lit a LED ({} LEDs)",
                    zone.leds()
                );
                assert!(
                    !seen.contains(&a),
                    "{id} mode {mode} is identical to an earlier mode ({} LEDs)",
                    zone.leds()
                );
                seen.push(a);
            }
        }
    }
}

#[test]
fn music_v1_follows_the_audio() {
    let reg = registry();
    let zone = Zone::Strip71(sk0134());
    for mode in 1..=8 {
        let params = params_with(&[("mode", serde_json::json!(mode))]);
        let quiet = run(&reg, "MusicV1", &params, &zone, &Signals::default(), 60);
        let loud = run(&reg, "MusicV1", &params, &zone, &loud_signals(), 60);
        let light = |frames: &[Vec<Rgb>]| -> u64 {
            frames
                .iter()
                .flatten()
                .map(|c| u64::from(c.r) + u64::from(c.g) + u64::from(c.b))
                .sum()
        };
        assert_ne!(quiet, loud, "MusicV1 mode {mode} ignores the audio");
        // The chase (mode 7) runs without audio too; it only speeds up.
        if mode != 7 {
            assert!(light(&loud) > light(&quiet), "MusicV1 mode {mode}");
        }
    }
}

#[test]
fn plasma_moves_and_fills_the_zone() {
    let reg = registry();
    let sig = Signals::default();
    let zone = Zone::Matrix10x6;
    let f = run(&reg, "Plasma", &EffectParams::default(), &zone, &sig, 60);
    assert_eq!(lit(&f[0]), 60);
    assert_ne!(f[0], f[59]);
    let fast = run(
        &reg,
        "Plasma",
        &params_with(&[("speed", serde_json::json!(5000))]),
        &zone,
        &sig,
        60,
    );
    assert_ne!(f[59], fast[59]);
}

#[test]
fn comet_breathing_rainbow_wave_draw_and_are_deterministic() {
    let reg = registry();
    let sig = Signals::default();
    for id in ["Comet", "Breathing", "RainbowWave"] {
        for zone in zones() {
            let a = run(&reg, id, &EffectParams::default(), &zone, &sig, 30);
            let b = run(&reg, id, &EffectParams::default(), &zone, &sig, 30);
            assert_eq!(a, b, "{id} is not deterministic");
            assert!(
                a.iter().any(|f| lit(f) > 0),
                "{id} never lit a LED on {} LEDs",
                zone.leds()
            );
        }
    }
}

#[test]
fn audio_visualizer_reacts_to_a_synthetic_spectrum() {
    let reg = registry();
    let mut audio = AudioSpectrum::default();
    for (i, b) in audio.bins.iter_mut().enumerate() {
        *b = if i < 40 { 0.9 } else { 0.1 };
    }
    audio.amplitude = 0.8;
    let loud = Signals {
        audio,
        screen: ScreenGrid::default(),
    };
    for zone in zones() {
        let on = run(
            &reg,
            "AudioVisualizer",
            &EffectParams::default(),
            &zone,
            &loud,
            60,
        );
        assert!(on.iter().any(|f| lit(f) > 0), "no output with audio");
        let silent = run(
            &reg,
            "AudioVisualizer",
            &EffectParams::default(),
            &zone,
            &Signals::default(),
            60,
        );
        assert_ne!(on.last(), silent.last(), "output ignores the spectrum");
    }
}

#[test]
fn screen_mirror_shows_the_captured_picture() {
    let reg = registry();
    let mut screen = ScreenGrid::default();
    screen.cells.fill([200, 40, 10]);
    let sig = Signals {
        audio: AudioSpectrum::default(),
        screen,
    };
    let params = EffectParams::default();
    for zone in zones() {
        let frames = run(&reg, "ScreenMirror", &params, &zone, &sig, 120);
        let last = frames.last().unwrap();
        assert!(lit(last) > zone.leds() / 2, "mirror is mostly black");
        let c = last[last.len() / 2];
        assert!(c.r > c.g && c.g > c.b, "wrong color {c:?}");
    }
    // The per-channel calibration (a stored parameter) removes red entirely at 0.
    let mut no_red = EffectParams::default();
    no_red
        .values
        .insert("redCalibration".into(), serde_json::json!(0.0));
    let frames = run(&reg, "ScreenMirror", &no_red, &Zone::Matrix10x6, &sig, 120);
    assert!(frames.last().unwrap().iter().all(|c| c.r == 0));
    // Black screen -> black LEDs.
    let black = run(
        &reg,
        "ScreenMirror",
        &params,
        &Zone::Matrix10x6,
        &Signals::default(),
        30,
    );
    assert_eq!(lit(black.last().unwrap()), 0);
}

/// Every select option and the flipped toggles, one parameter at a time, must run cleanly.
#[test]
fn alternative_parameter_values_run_cleanly() {
    use zerorgb_core::params::ParamKind;
    let reg = registry();
    let mut audio = AudioSpectrum::default();
    audio.bins[3] = 0.8;
    audio.amplitude = 0.5;
    let sig = Signals {
        audio,
        screen: ScreenGrid::default(),
    };
    let zone = Zone::Strip71(sk0134());
    for p in &reg.plugins {
        for spec in p.specs() {
            let mut alternatives = Vec::new();
            match spec.kind {
                ParamKind::Select => {
                    alternatives.extend(spec.options.iter().map(|o| o.value.clone()));
                }
                ParamKind::Toggle => {
                    alternatives.push(serde_json::Value::Bool(
                        !spec.default.as_bool().unwrap_or(false),
                    ));
                }
                ParamKind::Slider => {
                    alternatives.push(serde_json::json!(spec.min.unwrap_or(0.0)));
                    alternatives.push(serde_json::json!(spec.max.unwrap_or(1.0)));
                }
                _ => {}
            }
            for v in alternatives {
                let mut params = EffectParams::default();
                params.values.insert(spec.key.clone(), v);
                run(&reg, &p.id, &params, &zone, &sig, 6);
            }
        }
    }
}

#[test]
fn bundled_effects_match_the_files_on_disk() {
    let bundled = zerorgb_plugin_host::effect::load_bundled_effects();
    assert!(bundled.errors.is_empty(), "{:?}", bundled.errors);
    let disk = registry();
    assert_eq!(bundled.plugins.len(), 58);
    for (a, b) in bundled.plugins.iter().zip(&disk.plugins) {
        assert_eq!(a.descriptor, b.descriptor, "{}", a.id);
    }
    // A directory of the same id overrides the built-in one.
    let merged = zerorgb_plugin_host::effect::load_effects(&[effects_dir().join("..")]);
    assert_eq!(merged.plugins.len(), 58);
    assert!(merged.plugins.iter().all(|p| p.dir.is_some()));
}

/// Steady-state cost per rendered frame at 60 fps (one tick each) on the 71-LED strip, after the
/// script is loaded and warmed up; run with
/// `cargo test --release -p zerorgb-plugin-host --test effects -- --ignored --nocapture`.
#[test]
#[ignore = "timing report"]
fn frame_cost_report() {
    let reg = registry();
    let mut audio = AudioSpectrum::default();
    for (i, b) in audio.bins.iter_mut().enumerate() {
        *b = 0.5 * (1.0 - i as f32 / BINS as f32);
    }
    audio.amplitude = 0.5;
    let mut screen = ScreenGrid::default();
    for (i, c) in screen.cells.iter_mut().enumerate() {
        *c = [(i % GRID_COLS * 4) as u8, (i / GRID_COLS * 7) as u8, 128];
    }
    let sig = Signals { audio, screen };
    let positions = sk0134();
    let mut rows = Vec::new();
    for p in &reg.plugins {
        let mut fx = p.instantiate(&EffectParams::default()).unwrap();
        let mut out = vec![Rgb::BLACK; positions.len()];
        let mut frame = |f: usize, fx: &mut zerorgb_plugin_host::effect::EffectInstance| {
            let ctx = RenderContext {
                time: 1.0 + f as f64 / 60.0,
                signals: &sig,
                matrix: None,
                positions: Some(&positions),
            };
            fx.render(&ctx, &mut out);
        };
        for f in 0..30 {
            frame(f, &mut fx);
        }
        let t = std::time::Instant::now();
        for f in 30..150 {
            frame(f, &mut fx);
        }
        rows.push((p.id.clone(), t.elapsed().as_secs_f64() * 1000.0 / 120.0));
    }
    // The V1-style effects and the plasma: every mode, the worst one decides.
    for id in ["Plasma", "ColorfulV1", "MarqueeV1", "MusicV1"] {
        let p = reg.get(&format!("fx.{id}")).unwrap();
        let modes = if id == "Plasma" { 1 } else { 8 };
        for mode in 1..=modes {
            let params = params_with(&[("mode", serde_json::json!(mode))]);
            let mut fx = p.instantiate(&params).unwrap();
            let mut out = vec![Rgb::BLACK; positions.len()];
            let mut frame = |f: usize| {
                let ctx = RenderContext {
                    time: 1.0 + f as f64 / 60.0,
                    signals: &sig,
                    matrix: None,
                    positions: Some(&positions),
                };
                fx.render(&ctx, &mut out);
            };
            (0..30).for_each(&mut frame);
            let t = std::time::Instant::now();
            (30..150).for_each(&mut frame);
            rows.push((
                format!("{id} mode {mode}"),
                t.elapsed().as_secs_f64() * 1000.0 / 120.0,
            ));
        }
    }
    rows.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (id, ms) in &rows {
        println!(
            "{id:<22} {ms:7.3} ms/frame  {:5.2}% of a core at 60 fps",
            ms / 16.667 * 100.0
        );
    }
}

#[test]
#[ignore = "micro benchmark"]
fn micro_bench() {
    let dir = std::path::PathBuf::from(std::env::var("FXBENCH").unwrap());
    let reg = load_effect_plugins(&[dir]);
    let p = &reg.plugins[0];
    let mut fx = p.instantiate(&EffectParams::default()).unwrap();
    let sig = Signals::default();
    let mut out = vec![Rgb::BLACK; 688];
    for f in 0..300 {
        let ctx = RenderContext {
            time: f as f64 / 60.0,
            signals: &sig,
            matrix: None,
            positions: None,
        };
        if f == 100 {
            println!("start");
        }
        fx.render(&ctx, &mut out);
    }
    let t = std::time::Instant::now();
    for f in 300..900 {
        let ctx = RenderContext {
            time: f as f64 / 60.0,
            signals: &sig,
            matrix: None,
            positions: None,
        };
        fx.render(&ctx, &mut out);
    }
    println!(
        "{:.4} ms/frame for 688 buffer:set",
        t.elapsed().as_secs_f64() * 1000.0 / 600.0
    );
}
