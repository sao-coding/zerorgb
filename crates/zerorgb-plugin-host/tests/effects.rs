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
            time: 1.0 + f as f64 / 30.0,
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
    assert_eq!(reg.plugins.len(), 54);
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
    assert_eq!(bundled.plugins.len(), 54);
    for (a, b) in bundled.plugins.iter().zip(&disk.plugins) {
        assert_eq!(a.descriptor, b.descriptor, "{}", a.id);
    }
    // A directory of the same id overrides the built-in one.
    let merged = zerorgb_plugin_host::effect::load_effects(&[effects_dir().join("..")]);
    assert_eq!(merged.plugins.len(), 54);
    assert!(merged.plugins.iter().all(|p| p.dir.is_some()));
}

/// Cost per rendered frame at 30 fps (two 60 Hz ticks each) on the 71-LED strip; run with
/// `cargo test --release -p zerorgb-plugin-host --test effects -- --ignored --nocapture`.
#[test]
#[ignore = "timing report"]
fn frame_cost_report() {
    let reg = registry();
    let mut audio = AudioSpectrum::default();
    audio.bins.fill(0.4);
    audio.amplitude = 0.5;
    let sig = Signals {
        audio,
        screen: ScreenGrid::default(),
    };
    let zone = Zone::Strip71(sk0134());
    let mut worst = (String::new(), 0.0f64);
    for p in &reg.plugins {
        let t = std::time::Instant::now();
        run(&reg, &p.id, &EffectParams::default(), &zone, &sig, 60);
        let ms = t.elapsed().as_secs_f64() * 1000.0 / 60.0;
        println!("{:<22} {ms:7.2} ms/frame", p.id);
        if ms > worst.1 {
            worst = (p.id.clone(), ms);
        }
    }
    println!("worst: {} {:.2} ms", worst.0, worst.1);
}
