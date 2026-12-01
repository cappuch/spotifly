//! Spectrum analysis for the visualizers.

use rustfft::{Fft, FftPlanner, num_complex::Complex};
use std::sync::Arc;

pub const FFT: usize = 4096;
pub const COLUMNS: usize = 64;

/// What the visualizers draw.
#[derive(Clone)]
pub struct Spectrum {
    /// 0..1 per log-spaced column, low to high.
    pub levels: [f32; COLUMNS],
    /// Recent waveform, -1..1.
    pub wave: [f32; 256],
    pub bass: f32,
    pub energy: f32,
}

impl Default for Spectrum {
    fn default() -> Self {
        Spectrum { levels: [0.; COLUMNS], wave: [0.; 256], bass: 0., energy: 0. }
    }
}

impl Spectrum {
    /// Rises fast, falls slowly.
    pub fn ease(&mut self, target: &Spectrum, dt: f32) {
        let mix = |v: &mut f32, t: f32| {
            let rate = if t > *v { 26. } else { 7. };
            *v += (t - *v) * (1. - (-rate * dt).exp());
        };
        for i in 0..COLUMNS {
            mix(&mut self.levels[i], target.levels[i]);
        }
        mix(&mut self.bass, target.bass);
        mix(&mut self.energy, target.energy);
        let k = 1. - (-30. * dt).exp();
        for i in 0..self.wave.len() {
            self.wave[i] += (target.wave[i] - self.wave[i]) * k;
        }
    }

    /// Placeholder motion for demo mode, where there's no audio at all.
    pub fn imitation(t: f32) -> Spectrum {
        let mut s = Spectrum::default();
        let beat = (1. - (t * 2.05).fract()).powi(3);
        for i in 0..COLUMNS {
            let x = i as f32 / COLUMNS as f32;
            let wobble = ((t * 3.1 + x * 19.).sin() * (t * 1.7 - x * 31.).sin() + 1.) * 0.5;
            let n = ((x * 127. + (t * 9.).floor()) * 12.9898).sin() * 43758.547;
            let noise = n - n.floor();
            s.levels[i] = ((1. - x * 0.75) * (0.25 + 0.4 * wobble + 0.2 * noise) + beat * (1. - x * 3.).max(0.) * 0.5).clamp(0., 1.);
        }
        for (i, w) in s.wave.iter_mut().enumerate() {
            let x = i as f32 / 256.;
            *w = ((x * 25. + t * 7.).sin() * 0.45 + (x * 61. - t * 11.).sin() * 0.2) * (0.5 + 0.5 * beat);
        }
        s.summarize();
        s
    }

    fn summarize(&mut self) {
        self.bass = self.levels[..10].iter().sum::<f32>() / 10.;
        self.energy = self.levels.iter().sum::<f32>() / COLUMNS as f32;
    }
}

pub struct Analyzer {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    buf: Vec<Complex<f32>>,
}

impl Analyzer {
    pub fn new() -> Self {
        let window = (0..FFT).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FFT as f32).cos()).collect();
        Analyzer { fft: FftPlanner::new().plan_fft_forward(FFT), window, buf: vec![Complex::default(); FFT] }
    }

    /// `mono` must hold the latest `FFT` samples.
    pub fn analyze(&mut self, mono: &[f32], rate: f32) -> Spectrum {
        for ((b, s), w) in self.buf.iter_mut().zip(mono).zip(&self.window) {
            *b = Complex::new(s * w, 0.);
        }
        self.fft.process(&mut self.buf);
        let mut out = Spectrum::default();
        let hz = rate / FFT as f32;
        let edge = |i: usize| 35. * (16_000f32 / 35.).powf(i as f32 / COLUMNS as f32);
        for i in 0..COLUMNS {
            let lo = ((edge(i) / hz) as usize).clamp(1, FFT / 2 - 2);
            let hi = ((edge(i + 1) / hz).ceil() as usize).clamp(lo + 1, FFT / 2);
            let peak = self.buf[lo..hi].iter().map(|c| c.norm()).fold(0., f32::max);
            // A full-scale sine reads FFT/4 through a Hann window. Lift the top
            // end, since music falls off with frequency.
            let db = 20. * (peak / (FFT as f32 / 4.)).max(1e-7).log10() + i as f32 / COLUMNS as f32 * 14.;
            out.levels[i] = ((db + 62.) / 58.).clamp(0., 1.);
        }
        let tail = &mono[mono.len() - 1024..];
        for (i, w) in out.wave.iter_mut().enumerate() {
            *w = tail[i * 4..i * 4 + 4].iter().sum::<f32>() / 4.;
        }
        out.summarize();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spectrum_peaks_where_the_tone_is() {
        let mono: Vec<f32> = (0..FFT).map(|i| (std::f32::consts::TAU * 1000. * i as f32 / 48_000.).sin() * 0.2).collect();
        let s = Analyzer::new().analyze(&mono, 48_000.);
        let top = (0..COLUMNS).max_by(|a, b| s.levels[*a].total_cmp(&s.levels[*b])).unwrap();
        let expect = ((1000f32 / 35.).ln() / (16_000f32 / 35.).ln() * COLUMNS as f32) as usize;
        assert!(top.abs_diff(expect) <= 1, "{top} vs {expect}");
        assert!(Analyzer::new().analyze(&[0.; FFT], 48_000.).energy == 0.);
    }
}
