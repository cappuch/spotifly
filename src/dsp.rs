//! Equalizer and spectrum analysis. No I/O, no allocation on the audio path.

use rustfft::{Fft, FftPlanner, num_complex::Complex};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const BANDS: usize = 10;
pub const FREQS: [f32; BANDS] = [32., 64., 125., 250., 500., 1000., 2000., 4000., 8000., 16000.];
pub const LABELS: [&str; BANDS] = ["32", "64", "125", "250", "500", "1K", "2K", "4K", "8K", "16K"];
pub const MAX_DB: f32 = 12.;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Eq {
    pub on: bool,
    pub gains: [f32; BANDS],
    pub preamp: f32,
}

impl Default for Eq {
    fn default() -> Self {
        Eq { on: false, gains: [0.; BANDS], preamp: 0. }
    }
}

impl Eq {
    /// Clamps values read from disk.
    pub fn sane(mut self) -> Self {
        for g in self.gains.iter_mut().chain([&mut self.preamp]) {
            *g = if g.is_finite() { g.clamp(-MAX_DB, MAX_DB) } else { 0. };
        }
        self
    }
}

pub const PRESETS: [(&str, [f32; BANDS]); 12] = [
    ("Flat", [0.; BANDS]),
    ("Bass Boost", [6., 5., 4., 2.5, 1., 0., 0., 0., 0., 0.]),
    ("Bass Cut", [-6., -5., -4., -2.5, -1., 0., 0., 0., 0., 0.]),
    ("Treble Boost", [0., 0., 0., 0., 0., 1., 2.5, 4., 5., 6.]),
    ("Vocal", [-2., -3., -2., 1., 3.5, 4., 3.5, 2., 0., -1.5]),
    ("Acoustic", [4., 4., 3., 1., 1.5, 1.5, 3., 3.5, 3., 2.]),
    ("Electronic", [4.5, 4., 1., 0., -2., 2., 1., 1., 4., 5.]),
    ("Hip-Hop", [5., 4.5, 1.5, 3., -1., -1., 1.5, -0.5, 2., 3.]),
    ("Rock", [5., 4., 3., 1.5, -0.5, -1., 0.5, 2.5, 3.5, 4.5]),
    ("Classical", [4.5, 3.5, 3., 2.5, -1.5, -1.5, 0., 2., 3., 3.5]),
    ("Late Night", [-3., -2., 0., 1.5, 2.5, 2.5, 2., 1., -0.5, -2.]),
    ("Small Speakers", [5.5, 4.5, 3.5, 2.5, 1., 0., -1., -2., -3., -3.5]),
];

#[derive(Clone, Copy, Default)]
struct Coeffs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

/// RBJ cookbook: shelves at the ends, peaks between.
fn coeffs(band: usize, gain_db: f32, rate: f64) -> Coeffs {
    let f = (FREQS[band] as f64).min(rate * 0.45);
    let a = 10f64.powf(gain_db as f64 / 40.);
    let w = std::f64::consts::TAU * f / rate;
    let (sin, cos) = w.sin_cos();
    let (b0, b1, b2, a0, a1, a2);
    if band == 0 || band == BANDS - 1 {
        let alpha = sin / 2. * std::f64::consts::SQRT_2;
        let r = 2. * a.sqrt() * alpha;
        let s = if band == 0 { 1. } else { -1. };
        b0 = a * ((a + 1.) - s * (a - 1.) * cos + r);
        b1 = s * 2. * a * ((a - 1.) - s * (a + 1.) * cos);
        b2 = a * ((a + 1.) - s * (a - 1.) * cos - r);
        a0 = (a + 1.) + s * (a - 1.) * cos + r;
        a1 = s * -2. * ((a - 1.) + s * (a + 1.) * cos);
        a2 = (a + 1.) + s * (a - 1.) * cos - r;
    } else {
        let alpha = sin / (2. * 1.41);
        b0 = 1. + alpha * a;
        b1 = -2. * cos;
        b2 = 1. - alpha * a;
        a0 = 1. + alpha / a;
        a1 = -2. * cos;
        a2 = 1. - alpha / a;
    }
    Coeffs { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
}

/// Combined response in dB, for drawing the curve.
pub fn response(eq: &Eq, freq: f32) -> f32 {
    let rate = 48_000.;
    let w = std::f64::consts::TAU * freq as f64 / rate;
    let mut db = eq.preamp as f64;
    for (i, g) in eq.gains.iter().enumerate() {
        let c = coeffs(i, *g, rate);
        let z = Complex::from_polar(1., -w);
        let z2 = z * z;
        let h = (z * c.b1 + z2 * c.b2 + c.b0) / (z * c.a1 + z2 * c.a2 + 1.);
        db += 20. * h.norm().max(1e-9).log10();
    }
    db as f32
}

/// Stereo ten-band equalizer whose settings glide rather than jump.
pub struct Equalizer {
    rate: f64,
    target: Eq,
    gains: [f32; BANDS],
    preamp: f32,
    c: [Coeffs; BANDS],
    z: [[[f64; 2]; BANDS]; 2],
    moving: bool,
}

impl Equalizer {
    pub fn new(rate: f64) -> Self {
        let mut eq = Equalizer {
            rate, target: Eq::default(), gains: [0.; BANDS], preamp: 0.,
            c: Default::default(), z: Default::default(), moving: true,
        };
        eq.glide(0);
        eq
    }

    pub fn set(&mut self, eq: Eq) {
        if eq != self.target {
            self.target = eq;
            self.moving = true;
        }
    }

    fn glide(&mut self, frames: usize) {
        let k = 1. - (-(frames as f64) / (0.04 * self.rate)).exp() as f32;
        let mut moving = false;
        let on = self.target.on;
        let mut step = |v: &mut f32, t: f32| {
            let t = if on { t } else { 0. };
            *v += (t - *v) * k;
            if (*v - t).abs() < 0.005 { *v = t } else { moving = true }
        };
        for i in 0..BANDS {
            step(&mut self.gains[i], self.target.gains[i]);
        }
        step(&mut self.preamp, self.target.preamp);
        for i in 0..BANDS {
            self.c[i] = coeffs(i, self.gains[i], self.rate);
        }
        self.moving = moving;
    }

    /// In place, interleaved stereo.
    pub fn process(&mut self, buf: &mut [f32]) {
        // Short blocks keep a glide free of zipper noise.
        for block in buf.chunks_mut(128) {
            if self.moving {
                self.glide(block.len() / 2);
            }
            if !self.moving && self.preamp == 0. && self.gains.iter().all(|g| *g == 0.) {
                // Off and settled: pass the samples through untouched.
                self.z = Default::default();
                continue;
            }
            let pre = 10f64.powf(self.preamp as f64 / 20.);
            for frame in block.chunks_exact_mut(2) {
                for ch in 0..2 {
                    let mut x = frame[ch] as f64 * pre;
                    for i in 0..BANDS {
                        let (c, z) = (&self.c[i], &mut self.z[ch][i]);
                        let y = c.b0 * x + z[0];
                        z[0] = c.b1 * x - c.a1 * y + z[1];
                        z[1] = c.b2 * x - c.a2 * y;
                        x = y;
                    }
                    frame[ch] = soft_limit(x as f32);
                }
            }
        }
    }
}

/// Transparent below 0.9, then rounds off instead of clipping.
fn soft_limit(x: f32) -> f32 {
    let a = x.abs();
    if a <= 0.9 { x } else { x.signum() * (0.9 + 0.1 * ((a - 0.9) / 0.1).tanh()) }
}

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

    fn sine(freq: f32, n: usize) -> Vec<f32> {
        (0..n).flat_map(|i| {
            let s = (std::f32::consts::TAU * freq * i as f32 / 48_000.).sin() * 0.2;
            [s, s]
        }).collect()
    }
    fn rms(b: &[f32]) -> f32 {
        (b.iter().map(|s| s * s).sum::<f32>() / b.len() as f32).sqrt()
    }
    fn gain_at(eq: Eq, freq: f32) -> f32 {
        let mut e = Equalizer::new(48_000.);
        e.set(eq);
        let mut b = sine(freq, 96_000);
        let before = rms(&b[96_000..]);
        e.process(&mut b);
        20. * (rms(&b[96_000..]) / before).log10()
    }

    #[test]
    fn boosts_only_the_chosen_band() {
        for (band, freq) in [(0, 14.), (5, 1000.), (9, 18_000.)] {
            let mut eq = Eq { on: true, ..Eq::default() };
            eq.gains[band] = 6.;
            let g = gain_at(eq, freq);
            assert!((4.5..6.6).contains(&g), "band {band}: {g}");
            let elsewhere = if band == 5 { 60. } else { 1000. };
            assert!(gain_at(eq, elsewhere).abs() < 0.4);
            // The drawn curve matches what's heard.
            assert!((response(&eq, freq) - g).abs() < 0.4);
        }
    }

    #[test]
    fn off_is_bit_exact() {
        let mut e = Equalizer::new(44_100.);
        let src = sine(440., 4096);
        let mut b = src.clone();
        e.process(&mut b);
        assert_eq!(src, b);
        // And again after being switched on and off.
        e.set(Eq { on: true, gains: [5.; BANDS], preamp: -2. });
        e.process(&mut sine(440., 48_000));
        e.set(Eq::default());
        e.process(&mut sine(440., 96_000));
        let mut b = src.clone();
        e.process(&mut b);
        assert_eq!(src, b);
    }

    #[test]
    fn extreme_settings_stay_bounded_and_smooth() {
        let mut e = Equalizer::new(44_100.);
        e.set(Eq { on: true, gains: [12.; BANDS], preamp: 12. });
        let mut b: Vec<f32> = sine(80., 48_000).iter().map(|s| s * 5.).collect();
        e.process(&mut b);
        assert!(b.iter().all(|s| s.is_finite() && s.abs() <= 1.0));
        // Turning a band up mid-note doesn't click.
        let mut e = Equalizer::new(48_000.);
        let mut b = sine(100., 9_600);
        e.process(&mut b[..9_600]);
        e.set(Eq { on: true, gains: [0., 0., 12., 0., 0., 0., 0., 0., 0., 0.], preamp: 0. });
        e.process(&mut b[9_600..]);
        let jump = b.chunks(2).map(|f| f[0]).collect::<Vec<_>>().windows(2).map(|w| (w[1] - w[0]).abs()).fold(0., f32::max);
        assert!(jump < 0.02, "{jump}");
    }

    #[test]
    fn spectrum_peaks_where_the_tone_is() {
        let mono: Vec<f32> = sine(1000., FFT).chunks(2).map(|f| f[0]).collect();
        let s = Analyzer::new().analyze(&mono, 48_000.);
        let top = (0..COLUMNS).max_by(|a, b| s.levels[*a].total_cmp(&s.levels[*b])).unwrap();
        let expect = ((1000f32 / 35.).ln() / (16_000f32 / 35.).ln() * COLUMNS as f32) as usize;
        assert!(top.abs_diff(expect) <= 1, "{top} vs {expect}");
        assert!(Analyzer::new().analyze(&[0.; FFT], 48_000.).energy == 0.);
    }

    #[test]
    fn bad_settings_are_tamed() {
        let e = Eq { on: true, gains: [f32::NAN; BANDS], preamp: 99. }.sane();
        assert_eq!((e.gains[0], e.preamp), (0., 12.));
    }
}
