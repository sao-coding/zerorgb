use crate::params::{EffectMeta, ParamValues};
use crate::Rgb;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What a zone should show. Rendered by `zerorgb-engine` into per-LED colors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum LightingMode {
    Off,
    Static {
        color: Rgb,
    },
    Effect {
        effect: String,
        #[serde(default)]
        params: EffectParams,
    },
    /// Raw per-LED colors set by an API client; held until replaced.
    Direct {
        colors: Vec<Rgb>,
    },
}

impl Default for LightingMode {
    fn default() -> Self {
        LightingMode::Effect {
            effect: "rainbow_wave".into(),
            params: EffectParams::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectParams {
    /// 0..=100
    #[serde(default = "d50")]
    pub speed: u8,
    /// 0..=100
    #[serde(default = "d100")]
    pub brightness: u8,
    /// Effect palette; meaning depends on the effect. Empty = effect default.
    #[serde(default)]
    pub colors: Vec<Rgb>,
    #[serde(default)]
    pub reverse: bool,
    /// 1..=16. Rolling-average window (in frames) an audio effect applies to the spectrum.
    #[serde(default = "d8")]
    pub smoothness: u8,
    /// Values of the effect's generic parameters (plugin effects), by `ParamSpec::key`.
    /// Missing keys use the spec default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: ParamValues,
}

fn d8() -> u8 {
    8
}

fn d50() -> u8 {
    50
}
fn d100() -> u8 {
    100
}

impl Default for EffectParams {
    fn default() -> Self {
        Self {
            speed: 50,
            brightness: 100,
            colors: Vec::new(),
            reverse: false,
            smoothness: 8,
            values: ParamValues::new(),
        }
    }
}

/// Mirror a device's matrix / per-LED layout (for devices mounted the other way round).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneFlip {
    #[serde(default)]
    pub horizontal: bool,
    #[serde(default)]
    pub vertical: bool,
}

impl ZoneFlip {
    pub fn is_identity(&self) -> bool {
        !self.horizontal && !self.vertical
    }

    /// Mirror per-LED screen positions (`x` right, `y` down, 0..=1).
    pub fn apply_positions(&self, positions: &mut [[f32; 2]]) {
        for p in positions {
            if self.horizontal {
                p[0] = 1.0 - p[0];
            }
            if self.vertical {
                p[1] = 1.0 - p[1];
            }
        }
    }

    /// Mirror the colors of a row-major `width x height` matrix.
    pub fn apply_matrix(&self, colors: &mut [Rgb], width: usize, height: usize) {
        if width == 0 || height == 0 || colors.len() != width * height {
            return;
        }
        if self.horizontal {
            for row in colors.chunks_mut(width) {
                row.reverse();
            }
        }
        if self.vertical {
            for y in 0..height / 2 {
                for x in 0..width {
                    colors.swap(y * width + x, (height - 1 - y) * width + x);
                }
            }
        }
    }
}

/// Description of a built-in effect, for UIs / API discovery.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectDescriptor {
    pub id: String,
    pub name: String,
    /// How many palette colors the effect uses (0 = none / generated).
    pub color_count: u8,
    pub uses_speed: bool,
    /// The effect reads `EffectParams::smoothness` (audio effects).
    #[serde(default)]
    pub uses_smoothness: bool,
    /// Present for plugin effects: localized texts and the generic parameter schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Box<EffectMeta>>,
}

#[cfg(test)]
mod flip_tests {
    use super::*;

    fn c(n: u8) -> Rgb {
        Rgb { r: n, g: 0, b: 0 }
    }

    #[test]
    fn mirrors_matrix_rows_and_columns() {
        // 3x2:  0 1 2 / 3 4 5
        let base: Vec<Rgb> = (0..6).map(c).collect();
        let reds = |v: &[Rgb]| v.iter().map(|x| x.r).collect::<Vec<_>>();
        let mut h = base.clone();
        ZoneFlip {
            horizontal: true,
            vertical: false,
        }
        .apply_matrix(&mut h, 3, 2);
        assert_eq!(reds(&h), [2, 1, 0, 5, 4, 3]);
        let mut v = base.clone();
        ZoneFlip {
            horizontal: false,
            vertical: true,
        }
        .apply_matrix(&mut v, 3, 2);
        assert_eq!(reds(&v), [3, 4, 5, 0, 1, 2]);
        let mut both = base;
        ZoneFlip {
            horizontal: true,
            vertical: true,
        }
        .apply_matrix(&mut both, 3, 2);
        assert_eq!(reds(&both), [5, 4, 3, 2, 1, 0]);
    }

    #[test]
    fn mirrors_positions_and_ignores_bad_matrix_sizes() {
        let mut p = [[0.25, 0.1], [1.0, 0.0]];
        ZoneFlip {
            horizontal: true,
            vertical: true,
        }
        .apply_positions(&mut p);
        assert_eq!(p, [[0.75, 0.9], [0.0, 1.0]]);
        let mut short = vec![c(1), c(2), c(3)];
        ZoneFlip {
            horizontal: true,
            vertical: false,
        }
        .apply_matrix(&mut short, 2, 2);
        assert_eq!(short.iter().map(|x| x.r).collect::<Vec<_>>(), [1, 2, 3]);
        assert!(ZoneFlip::default().is_identity());
    }

    #[test]
    fn effect_params_without_values_stay_backward_compatible() {
        let p: EffectParams = serde_json::from_str(r#"{"speed":10}"#).unwrap();
        assert!(p.values.is_empty());
        let json = serde_json::to_string(&p).unwrap();
        assert!(!json.contains("values"));
    }
}
