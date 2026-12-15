//! Audio spectrum: log-spaced bands from mono PCM. Pure DSP, no IO; the capture side lives
//! in the runtime.

use realfft::num_complex::Complex;
use realfft::{RealFftPlanner, RealToComplex};
use std::sync::Arc;

/// Number of spectrum bands.
pub const BANDS: usize = 16;
/// FFT window length in samples.
pub const FFT_LEN: usize = 2048;
const F_MIN: f32 = 40.0;
const F_MAX: f32 = 16_000.0;
/// Bin magnitude (relative to full scale) mapped to 0 and to 1.
const FLOOR_DB: f32 = -75.0;
const CEIL_DB: f32 = -10.0;

/// Latest analysis result; all values 0..=1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioSpectrum {
    pub bands: [f32; BANDS],
    /// Overall loudness.
    pub level: f32,
}

impl Default for AudioSpectrum {
    fn default() -> Self {
        Self {
            bands: [0.0; BANDS],
            level: 0.0,
        }
    }
}

/// Inclusive FFT bin ranges for `bands` log-spaced bands between `F_MIN` and
/// `min(F_MAX, nyquist)`. Every band covers at least one bin and ranges never go backwards.
pub fn band_bins(sample_rate: u32, fft_len: usize, bands: usize) -> Vec<(usize, usize)> {
    let nyq = sample_rate as f32 / 2.0;
    let hi = F_MAX.min(nyq * 0.98);
    let lo = F_MIN.min(hi / 2.0);
    let bin_hz = sample_rate as f32 / fft_len as f32;
    let max_bin = fft_len / 2;
    let ratio = (hi / lo).powf(1.0 / bands as f32);
    let mut out = Vec::with_capacity(bands);
    let mut prev_end = 0usize;
    for i in 0..bands {
        let f0 = lo * ratio.powi(i as i32);
        let f1 = lo * ratio.powi(i as i32 + 1);
        let mut a = (f0 / bin_hz).round() as usize;
        let mut b = (f1 / bin_hz).round() as usize;
        a = a.max(1).max(prev_end.saturating_add(1).min(max_bin));
        b = b.max(a).min(max_bin);
        a = a.min(b);
        out.push((a, b));
        prev_end = b;
    }
    out
}

fn db_to_unit(db: f32) -> f32 {
    ((db - FLOOR_DB) / (CEIL_DB - FLOOR_DB)).clamp(0.0, 1.0)
}

pub struct SpectrumAnalyzer {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    ring: Vec<f32>,
    input: Vec<f32>,
    output: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    bins: Vec<(usize, usize)>,
    state: AudioSpectrum,
    /// Per-call multiplicative release of the previous value.
    release: f32,
}

impl SpectrumAnalyzer {
    pub fn new(sample_rate: u32) -> Self {
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT_LEN);
        let window = (0..FFT_LEN)
            .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (FFT_LEN as f32 - 1.0)).cos())
            .collect();
        Self {
            input: fft.make_input_vec(),
            output: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            window,
            ring: vec![0.0; FFT_LEN],
            bins: band_bins(sample_rate, FFT_LEN, BANDS),
            state: AudioSpectrum::default(),
            release: 0.85,
        }
    }

    /// Append mono samples (most recent last).
    pub fn push(&mut self, mono: &[f32]) {
        if mono.len() >= FFT_LEN {
            self.ring.copy_from_slice(&mono[mono.len() - FFT_LEN..]);
        } else {
            self.ring.rotate_left(mono.len());
            let n = self.ring.len();
            self.ring[n - mono.len()..].copy_from_slice(mono);
        }
    }

    /// Analyse the current window. Rises instantly, falls with a short release.
    pub fn analyze(&mut self) -> AudioSpectrum {
        for ((o, s), w) in self.input.iter_mut().zip(&self.ring).zip(&self.window) {
            *o = s * w;
        }
        let rms = (self.ring.iter().map(|s| s * s).sum::<f32>() / FFT_LEN as f32).sqrt();
        let mut next = AudioSpectrum {
            bands: [0.0; BANDS],
            level: ((20.0 * (rms + 1e-9).log10() + 60.0) / 45.0).clamp(0.0, 1.0),
        };
        if self
            .fft
            .process_with_scratch(&mut self.input, &mut self.output, &mut self.scratch)
            .is_ok()
        {
            // A full-scale sine under a Hann window peaks at FFT_LEN / 4.
            let norm = FFT_LEN as f32 / 4.0;
            for (band, &(a, b)) in next.bands.iter_mut().zip(&self.bins) {
                let peak = self.output[a..=b]
                    .iter()
                    .map(|c| c.norm())
                    .fold(0.0f32, f32::max);
                *band = db_to_unit(20.0 * (peak / norm + 1e-9).log10());
            }
        }
        for (s, n) in self.state.bands.iter_mut().zip(next.bands) {
            *s = n.max(*s * self.release);
        }
        self.state.level = next.level.max(self.state.level * self.release);
        self.state
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bins_are_ordered_and_cover_range() {
        for sr in [44_100, 48_000, 96_000] {
            let b = band_bins(sr, FFT_LEN, BANDS);
            assert_eq!(b.len(), BANDS);
            let mut prev = 0;
            for &(a, e) in &b {
                assert!(a >= 1 && a <= e && e <= FFT_LEN / 2, "{a}..{e}");
                assert!(a >= prev, "bands go backwards: {b:?}");
                prev = a;
            }
            assert!(b[0].0 <= 3, "first band near {F_MIN} Hz");
            // Last band reaches towards the top of the range.
            let top_hz = b[BANDS - 1].1 as f32 * sr as f32 / FFT_LEN as f32;
            assert!(top_hz > 12_000.0, "{top_hz}");
        }
    }

    #[test]
    fn low_sample_rate_stays_valid() {
        let b = band_bins(8_000, FFT_LEN, BANDS);
        assert!(b.iter().all(|&(a, e)| a <= e && e <= FFT_LEN / 2));
    }

    fn sine(freq: f32, sr: f32, n: usize, amp: f32) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (std::f32::consts::TAU * freq * i as f32 / sr).sin())
            .collect()
    }

    #[test]
    fn silence_is_zero() {
        let mut a = SpectrumAnalyzer::new(48_000);
        a.push(&vec![0.0; FFT_LEN]);
        let s = a.analyze();
        assert_eq!(s, AudioSpectrum::default());
    }

    #[test]
    fn tone_lights_the_matching_band() {
        let sr = 48_000.0;
        let bins = band_bins(48_000, FFT_LEN, BANDS);
        for freq in [100.0f32, 1000.0, 8000.0] {
            let mut a = SpectrumAnalyzer::new(48_000);
            a.push(&sine(freq, sr, FFT_LEN, 0.05));
            let s = a.analyze();
            let bin = (freq / (sr / FFT_LEN as f32)).round() as usize;
            let want = bins
                .iter()
                .position(|&(x, y)| bin >= x && bin <= y)
                .unwrap();
            let max = s
                .bands
                .iter()
                .enumerate()
                .max_by(|x, y| x.1.total_cmp(y.1))
                .unwrap()
                .0;
            assert_eq!(max, want, "{freq} Hz");
            assert!(s.bands[want] > 0.6, "{}", s.bands[want]);
            assert!(s.level > 0.3);
            assert!(s.bands.iter().all(|v| (0.0..=1.0).contains(v)));
        }
    }

    #[test]
    fn decays_after_sound_stops() {
        let mut a = SpectrumAnalyzer::new(48_000);
        a.push(&sine(1000.0, 48_000.0, FFT_LEN, 0.8));
        let loud = a.analyze();
        a.push(&vec![0.0; FFT_LEN]);
        let mut s = a.analyze();
        assert!(s.level < loud.level);
        for _ in 0..60 {
            s = a.analyze();
        }
        assert!(s.bands.iter().all(|&v| v < 0.01));
    }

    #[test]
    fn push_short_chunks_keeps_latest() {
        let mut a = SpectrumAnalyzer::new(48_000);
        a.push(&[1.0; 10]);
        a.push(&[2.0; 5]);
        assert_eq!(&a.ring[FFT_LEN - 5..], &[2.0; 5]);
        assert_eq!(&a.ring[FFT_LEN - 15..FFT_LEN - 5], &[1.0; 10]);
    }
}
