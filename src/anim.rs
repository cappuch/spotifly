//! Springs, keyed by name and advanced as they're read during rendering.

use gpui::SharedString;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    time::Instant,
};

struct Spring {
    value: f32,
    velocity: f32,
    at: Instant,
    frame: u64,
}

pub struct Anim {
    springs: RefCell<HashMap<SharedString, Spring>>,
    busy: Cell<bool>,
    frame: Cell<u64>,
    pub enabled: Cell<bool>,
}

impl Anim {
    pub fn new() -> Self {
        Anim { springs: RefCell::default(), busy: Cell::new(false), frame: Cell::new(0), enabled: Cell::new(true) }
    }

    /// Critically damped: quick, smooth and never overshoots. The first read
    /// starts from `from`. Higher `speed` is snappier.
    pub fn enter(&self, key: impl Into<SharedString>, from: f32, target: f32, speed: f32) -> f32 {
        let key = key.into();
        if !self.enabled.get() {
            self.springs.borrow_mut().remove(&key);
            return target;
        }
        let now = Instant::now();
        let mut map = self.springs.borrow_mut();
        let s = map.entry(key).or_insert(Spring { value: from, velocity: 0., at: now, frame: 0 });
        // A stall shouldn't make things jump.
        let dt = (now - s.at).as_secs_f32().min(0.05);
        (s.value, s.velocity) = step(s.value, s.velocity, target, speed, dt);
        s.at = now;
        s.frame = self.frame.get();
        if (s.value - target).abs() < 0.001 && s.velocity.abs() < 0.01 {
            s.value = target;
            s.velocity = 0.;
        } else {
            self.busy.set(true);
        }
        s.value
    }

    pub fn to(&self, key: impl Into<SharedString>, target: f32) -> f32 {
        self.enter(key, target, target, 18.)
    }

    /// 0 → 1 over time since `start`, eased out, delayed for staggered lists.
    pub fn since(&self, start: Instant, delay: f32, length: f32) -> f32 {
        if !self.enabled.get() {
            return 1.;
        }
        let t = ((start.elapsed().as_secs_f32() - delay) / length).clamp(0., 1.);
        if t < 1. {
            self.busy.set(true);
        }
        1. - (1. - t).powi(4)
    }

    /// Call once per render; true if another frame is needed.
    pub fn finish(&self) -> bool {
        let f = self.frame.get() + 1;
        self.frame.set(f);
        if f % 240 == 0 {
            self.springs.borrow_mut().retain(|_, s| f - s.frame < 240);
        }
        self.busy.replace(false)
    }
}

fn step(x: f32, v: f32, target: f32, w: f32, dt: f32) -> (f32, f32) {
    let d = x - target;
    let e = (-w * dt).exp();
    let k = v + w * d;
    (target + (d + k * dt) * e, (v - w * k * dt) * e)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settles_without_overshoot_at_any_frame_rate() {
        for dt in [1. / 120., 1. / 60., 1. / 20.] {
            let (mut x, mut v, mut t) = (0., 0., 0.);
            while t < 1. {
                (x, v) = step(x, v, 1., 18., dt);
                assert!((0. ..=1.0001).contains(&x), "{x}");
                t += dt;
            }
            assert!((x - 1.).abs() < 0.001);
        }
    }
    #[test]
    fn reenabled_motion_starts_from_the_current_layout() {
        let a = Anim::new();
        assert_eq!(a.to("sidebar", 1.), 1.);
        a.enabled.set(false);
        assert_eq!(a.to("sidebar", 0.), 0.);
        a.enabled.set(true);
        assert_eq!(a.to("sidebar", 0.), 0.);
        assert!(!a.finish());
    }

    #[test]
    fn disabled_is_instant() {
        let a = Anim::new();
        a.enabled.set(false);
        assert_eq!(a.enter("k", 0., 1., 10.), 1.);
        assert!(!a.finish());
    }
}
