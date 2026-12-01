//! Visualizers, drawn straight to the canvas.

use super::*;
use crate::{dsp::{self, Spectrum}, settings::Visual};
use std::f32::consts::TAU;

/// A patch of live backdrop blur filling its parent.
pub fn frost(radius: f32, corner: Pixels) -> impl IntoElement {
    canvas(|_, _, _| (), move |b, _, window, _| window.paint_backdrop_blur(b, corner, px(radius)))
        .absolute()
        .inset_0()
        .size_full()
}

pub fn round_quad(window: &mut Window, b: Bounds<Pixels>, r: Pixels, color: Hsla) {
    window.paint_quad(fill(b, color).corner_radii(r));
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) }
}

/// Bright, saturated relatives of the artwork's colour.
pub fn palette(tint: Hsla) -> [Hsla; 4] {
    let base = Hsla { s: tint.s.clamp(0.55, 0.95), l: 0.6, ..tint };
    let turn = |d: f32, l: f32| Hsla { h: (base.h + d).rem_euclid(1.), l, ..base };
    [turn(0., 0.6), turn(0.09, 0.64), turn(-0.1, 0.56), turn(0.2, 0.62)]
}

pub fn visualizer(kind: Visual, s: Spectrum, tint: Hsla, t: f32, blur: f32) -> AnyElement {
    let colors = palette(tint);
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let (x, y) = (f32::from(b.left()), f32::from(b.top()));
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            if w < 8. || h < 8. {
                return;
            }
            match kind {
                Visual::Aurora => aurora(window, b, (x, y, w, h), &s, &colors, t, blur),
                Visual::Bars => bars(window, (x, y, w, h), &s, &colors),
                Visual::Wave => wave(window, (x, y, w, h), &s, &colors, t),
                Visual::Orbit => orbit(window, (x, y, w, h), &s, &colors, t),
            }
        },
    )
    .size_full()
    .into_any_element()
}

type Area = (f32, f32, f32, f32);

/// Drifting lights that swell with the music, melted together by a heavy blur.
fn aurora(window: &mut Window, b: Bounds<Pixels>, (x, y, w, h): Area, s: &Spectrum, c: &[Hsla; 4], t: f32, blur: f32) {
    let unit = w.min(h);
    for i in 0..9 {
        let f = i as f32;
        let level = s.levels[(i * 6 + 2).min(dsp::COLUMNS - 1)];
        let speed = 0.10 + f * 0.013;
        let cx = x + w * (0.5 + 0.42 * (t * speed + f * 2.4).sin());
        let cy = y + h * (0.5 + 0.40 * (t * speed * 1.3 + f * 1.7).cos());
        let r = unit * (0.10 + 0.20 * level + 0.06 * s.bass);
        round_quad(window, rect(cx - r, cy - r, r * 2., r * 2.), px(r), c[i % 4].opacity(0.30 + 0.5 * level));
    }
    window.paint_backdrop_blur(b, px(0.), px(unit * 0.16 * blur.max(0.35)));
}

fn bars(window: &mut Window, (x, y, w, h): Area, s: &Spectrum, c: &[Hsla; 4]) {
    let n = dsp::COLUMNS;
    let step = w / n as f32;
    let bw = (step * 0.62).max(2.);
    let floor = y + h * 0.72;
    for i in 0..n {
        let level = s.levels[i];
        let bh = (level * h * 0.66).max(bw);
        let bx = x + i as f32 * step + (step - bw) / 2.;
        let color = mix(c[0], c[3], i as f32 / n as f32);
        round_quad(window, rect(bx, floor - bh, bw, bh), px(bw / 2.), color.opacity(0.55 + 0.45 * level));
        // Reflection.
        round_quad(window, rect(bx, floor + 6., bw, bh * 0.34), px(bw / 2.), color.opacity(0.14));
    }
}

fn wave(window: &mut Window, (x, y, w, h): Area, s: &Spectrum, c: &[Hsla; 4], t: f32) {
    let mid = y + h / 2.;
    for layer in 0..4 {
        let f = layer as f32;
        let amp = h * 0.42 * (1. - f * 0.16) * (0.35 + s.energy * 1.4);
        let thick = 3.5 - f * 0.6;
        let mut p = PathBuilder::stroke(px(thick));
        let points = 72;
        let at = |i: usize| {
            let u = i as f32 / (points - 1) as f32;
            // Fade to still at both ends.
            let env = envelope(u);
            let k = ((u * 255.) as usize + layer * 11) % 256;
            let sample = (s.wave[k] + s.wave[(k + 1) % 256] + s.wave[(k + 2) % 256]) / 3.;
            let drift = (u * 9. + t * (0.9 + f * 0.25) + f * 1.1).sin() * 0.16 * (0.3 + s.bass);
            point(px(x + u * w), px(mid + (sample + drift) * amp * env))
        };
        let mut prev = at(0);
        p.move_to(prev);
        for i in 1..points {
            let next = at(i);
            // Curve through midpoints so it stays smooth.
            p.curve_to(point((prev.x + next.x) / 2., (prev.y + next.y) / 2.), prev);
            prev = next;
        }
        p.line_to(prev);
        if let Ok(path) = p.build() {
            window.paint_path(path, c[layer].opacity(0.9 - f * 0.2));
        }
    }
}

/// 0 at both ends. sin(π) rounds below zero, and a negative base makes NaN.
fn envelope(u: f32) -> f32 {
    (u * std::f32::consts::PI).sin().max(0.).powf(1.3)
}

fn orbit(window: &mut Window, (x, y, w, h): Area, s: &Spectrum, c: &[Hsla; 4], t: f32) {
    let (cx, cy) = (x + w / 2., y + h / 2.);
    let unit = w.min(h) / 2.;
    let r0 = unit * (0.44 + s.bass * 0.06);
    for i in 0..2 {
        let r = r0 * (0.98 - i as f32 * 0.2 + s.bass * 0.1);
        round_quad(window, rect(cx - r, cy - r, r * 2., r * 2.), px(r), c[i].opacity(0.10 + s.bass * 0.16));
    }
    let n = dsp::COLUMNS * 2;
    for i in 0..n {
        // Mirrored, so the ends of the spectrum meet.
        let k = if i < dsp::COLUMNS { i } else { n - 1 - i };
        let level = s.levels[k];
        let a = i as f32 / n as f32 * TAU - TAU / 4. + t * 0.08;
        let (sin, cos) = a.sin_cos();
        let r1 = r0 + unit * (0.03 + 0.46 * level);
        let mut p = PathBuilder::stroke(px((unit * 0.013).max(2.)));
        p.move_to(point(px(cx + cos * r0), px(cy + sin * r0)));
        p.line_to(point(px(cx + cos * r1), px(cy + sin * r1)));
        if let Ok(path) = p.build() {
            window.paint_path(path, mix(c[2], c[1], k as f32 / dsp::COLUMNS as f32).opacity(0.5 + level * 0.5));
        }
    }
}

/// The short way round the colour wheel.
fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let mut d = b.h - a.h;
    if d > 0.5 { d -= 1. } else if d < -0.5 { d += 1. }
    Hsla { h: (a.h + d * t).rem_euclid(1.), s: a.s + (b.s - a.s) * t, l: a.l + (b.l - a.l) * t, a: a.a + (b.a - a.a) * t }
}

/// A faint spectrum along the bottom of the player bar.
pub fn ribbon(s: Spectrum, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            let n = 48;
            let step = w / n as f32;
            for i in 0..n {
                let level = s.levels[i * dsp::COLUMNS / n];
                let bh = level * h;
                let x = f32::from(b.left()) + i as f32 * step;
                round_quad(window, rect(x + 1., f32::from(b.bottom()) - bh, step - 2., bh), px(2.), color.opacity(0.06 + 0.16 * level));
            }
        },
    )
    .size_full()
}

/// The equalizer's response curve.
pub fn eq_curve(eq: crate::dsp::Eq, line: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            let mid = f32::from(b.top()) + h / 2.;
            let flat = crate::dsp::Eq { preamp: 0., ..eq };
            let at = |i: usize| {
                let u = i as f32 / 90.;
                let freq = 20. * 1000f32.powf(u);
                let db = if eq.on { dsp::response(&flat, freq) } else { 0. };
                point(px(f32::from(b.left()) + u * w), px(mid - (db / 16.).clamp(-1., 1.) * h / 2.))
            };
            let mut area = PathBuilder::fill();
            area.move_to(point(b.left(), px(mid)));
            let mut p = PathBuilder::stroke(px(2.));
            p.move_to(at(0));
            area.line_to(at(0));
            for i in 1..=90 {
                p.line_to(at(i));
                area.line_to(at(i));
            }
            area.line_to(point(b.right(), px(mid)));
            area.close();
            if let Ok(a) = area.build() {
                window.paint_path(a, line.opacity(0.16));
            }
            if let Ok(p) = p.build() {
                window.paint_path(p, line);
            }
        },
    )
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::{envelope, mix};
    use gpui::hsla;
    #[test]
    fn wave_ends_are_finite() {
        assert!((0..72).all(|i| envelope(i as f32 / 71.).is_finite()));
    }
    #[test]
    fn colours_mix_the_short_way() {
        let c = |h| hsla(h, 1., 0.5, 1.);
        let m = mix(c(0.95), c(0.05), 0.5).h;
        assert!(m < 0.001 || m > 0.999);
    }
}
