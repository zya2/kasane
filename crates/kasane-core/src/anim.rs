//! Keyframe animation: one scalar `Property` per channel.
//!
//! A property is either static or animated by keyframes. Between two
//! keyframes the value follows Hold / Linear / cubic-Bezier temporal
//! interpolation. Bezier handles are stored AE-style as (time offset,
//! value offset) from their keyframe, so the value graph and the speed
//! graph are both derived from exactly the same data.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Interpolation {
    Hold,
    Linear,
    Bezier,
}

/// Bezier handle relative to its keyframe: `dt` in frames (sign points
/// away from the keyframe: negative for the in-handle, positive for
/// the out-handle), `dv` in value units.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Tangent {
    pub dt: f64,
    pub dv: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Keyframe {
    /// Time in frames (comp time).
    pub time: f64,
    pub value: f64,
    /// Interpolation from this keyframe to the next.
    pub interp: Interpolation,
    pub in_tangent: Option<Tangent>,
    pub out_tangent: Option<Tangent>,
}

impl Keyframe {
    pub fn new(time: f64, value: f64) -> Self {
        Keyframe {
            time,
            value,
            interp: Interpolation::Linear,
            in_tangent: None,
            out_tangent: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Property {
    pub value: f64,
    pub animated: bool,
    /// Sorted by time, at most one keyframe per time.
    pub keyframes: Vec<Keyframe>,
    /// Expression DSL source (see expr.rs); None = keyframes only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
}

impl Property {
    pub fn new(value: f64) -> Self {
        Property {
            value,
            animated: false,
            keyframes: Vec::new(),
            expression: None,
        }
    }

    pub fn animated(pairs: &[(f64, f64)]) -> Self {
        let mut p = Property::new(pairs.first().map(|p| p.1).unwrap_or(0.0));
        p.animated = true;
        p.keyframes = pairs
            .iter()
            .filter(|(t, v)| t.is_finite() && v.is_finite())
            .map(|&(t, v)| Keyframe::new(t, v))
            .collect();
        p.keyframes.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
        p.keyframes.dedup_by(|a, b| (a.time - b.time).abs() < 1e-9);
        p
    }

    /// Value at `time` (frames). Outside the keyframed range the
    /// nearest keyframe value holds (AE behaviour).
    pub fn eval(&self, time: f64) -> f64 {
        if !self.animated || self.keyframes.is_empty() {
            return self.value;
        }
        let kfs = &self.keyframes;
        if time <= kfs[0].time {
            return kfs[0].value;
        }
        let last = &kfs[kfs.len() - 1];
        if time >= last.time {
            return last.value;
        }
        let i = match kfs.binary_search_by(|k| k.time.partial_cmp(&time).unwrap_or(std::cmp::Ordering::Equal)) {
            Ok(i) => return kfs[i].value,
            Err(i) => i - 1,
        };
        let a = &kfs[i];
        let b = &kfs[i + 1];
        segment_value(a, b, time)
    }

    /// d(value)/d(frame) at `time`, derived from the same segment
    /// curve as `eval` (speed graph).
    pub fn velocity(&self, time: f64) -> f64 {
        if !self.animated || self.keyframes.len() < 2 {
            return 0.0;
        }
        let kfs = &self.keyframes;
        if time < kfs[0].time || time >= kfs[kfs.len() - 1].time {
            return 0.0;
        }
        let i = match kfs.binary_search_by(|k| k.time.partial_cmp(&time).unwrap_or(std::cmp::Ordering::Equal)) {
            Ok(i) => i.min(kfs.len() - 2),
            Err(i) => i - 1,
        };
        let a = &kfs[i];
        let b = &kfs[i + 1];
        match a.interp {
            Interpolation::Hold => 0.0,
            Interpolation::Linear => {
                if (b.time - a.time).abs() < 1e-9 {
                    0.0
                } else {
                    (b.value - a.value) / (b.time - a.time)
                }
            }
            Interpolation::Bezier => {
                let (p0, p1, p2, p3) = bezier_points(a, b);
                let u = solve_u(p0.0, p1.0, p2.0, p3.0, time);
                let dt = cubic_deriv(p0.0, p1.0, p2.0, p3.0, u);
                let dv = cubic_deriv(p0.1, p1.1, p2.1, p3.1, u);
                if dt.abs() < 1e-9 {
                    0.0
                } else {
                    dv / dt
                }
            }
        }
    }

    /// Insert or replace the keyframe at `time`; enables animation.
    /// Returns the keyframe index.
    pub fn set_keyframe(&mut self, time: f64, value: f64) -> usize {
        self.animated = true;
        match self
            .keyframes
            .binary_search_by(|k| k.time.partial_cmp(&time).unwrap_or(std::cmp::Ordering::Equal))
        {
            Ok(i) => {
                self.keyframes[i].value = value;
                i
            }
            Err(i) => {
                self.keyframes.insert(i, Keyframe::new(time, value));
                i
            }
        }
    }

    pub fn remove_keyframe_at(&mut self, time: f64) -> bool {
        if let Ok(i) = self
            .keyframes
            .binary_search_by(|k| k.time.partial_cmp(&time).unwrap_or(std::cmp::Ordering::Equal))
        {
            self.keyframes.remove(i);
            if self.keyframes.is_empty() {
                self.animated = false;
            }
            true
        } else {
            false
        }
    }

    pub fn keyframe_at(&self, time: f64) -> Option<usize> {
        self.keyframes
            .iter()
            .position(|k| (k.time - time).abs() < 1e-6)
    }

    /// AE "Easy Ease" (F9): convert the segments around keyframe `i`
    /// to Bezier with handles at 1/3 of the neighbouring segments and
    /// zero end velocity.
    pub fn easy_ease(&mut self, i: usize) {
        if i >= self.keyframes.len() {
            return;
        }
        // Outgoing segment.
        if i + 1 < self.keyframes.len() {
            let dt = (self.keyframes[i + 1].time - self.keyframes[i].time) / 3.0;
            self.keyframes[i].interp = Interpolation::Bezier;
            self.keyframes[i].out_tangent = Some(Tangent { dt, dv: 0.0 });
        }
        // Incoming segment: the previous keyframe drives interp, this
        // keyframe carries the in-handle.
        if i > 0 {
            let dt = (self.keyframes[i].time - self.keyframes[i - 1].time) / 3.0;
            self.keyframes[i - 1].interp = Interpolation::Bezier;
            self.keyframes[i].in_tangent = Some(Tangent { dt: -dt, dv: 0.0 });
        }
    }

    /// Set the value the way the timeline UI does: if animated and a
    /// keyframe exists at `time`, edit it; if animated without one,
    /// add a keyframe; otherwise set the static value.
    pub fn set_value_at(&mut self, time: f64, value: f64) {
        if self.animated {
            self.set_keyframe(time, value);
        } else {
            self.value = value;
        }
    }
}

fn bezier_points(a: &Keyframe, b: &Keyframe) -> ((f64, f64), (f64, f64), (f64, f64), (f64, f64)) {
    let span = (b.time - a.time).max(1e-9);
    // Missing handles default to a linear-equivalent curve.
    let out = a.out_tangent.unwrap_or(Tangent {
        dt: span / 3.0,
        dv: (b.value - a.value) / 3.0,
    });
    let inn = b.in_tangent.unwrap_or(Tangent {
        dt: -span / 3.0,
        dv: -(b.value - a.value) / 3.0,
    });
    (
        (a.time, a.value),
        (a.time + out.dt, a.value + out.dv),
        (b.time + inn.dt, b.value + inn.dv),
        (b.time, b.value),
    )
}

fn cubic(p0: f64, p1: f64, p2: f64, p3: f64, u: f64) -> f64 {
    let v = 1.0 - u;
    v * v * v * p0 + 3.0 * v * v * u * p1 + 3.0 * v * u * u * p2 + u * u * u * p3
}

fn cubic_deriv(p0: f64, p1: f64, p2: f64, p3: f64, u: f64) -> f64 {
    let v = 1.0 - u;
    3.0 * v * v * (p1 - p0) + 6.0 * v * u * (p2 - p1) + 3.0 * u * u * (p3 - p2)
}

/// Solve cubic(u) = x for u in [0,1]: Newton with bisection fallback.
fn solve_u(p0: f64, p1: f64, p2: f64, p3: f64, x: f64) -> f64 {
    let mut u = if (p3 - p0).abs() > 1e-9 {
        ((x - p0) / (p3 - p0)).clamp(0.0, 1.0)
    } else {
        0.5
    };
    for _ in 0..8 {
        let err = cubic(p0, p1, p2, p3, u) - x;
        if err.abs() < 1e-9 {
            return u;
        }
        let d = cubic_deriv(p0, p1, p2, p3, u);
        if d.abs() < 1e-9 {
            break;
        }
        u = (u - err / d).clamp(0.0, 1.0);
    }
    // Bisection fallback (time handles are kept monotonic by the UI,
    // but never trust stored data).
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for _ in 0..40 {
        u = (lo + hi) / 2.0;
        if cubic(p0, p1, p2, p3, u) < x {
            lo = u;
        } else {
            hi = u;
        }
    }
    u
}

fn segment_value(a: &Keyframe, b: &Keyframe, time: f64) -> f64 {
    match a.interp {
        Interpolation::Hold => a.value,
        Interpolation::Linear => {
            let span = b.time - a.time;
            if span.abs() < 1e-9 {
                b.value
            } else {
                a.value + (b.value - a.value) * (time - a.time) / span
            }
        }
        Interpolation::Bezier => {
            let (p0, p1, p2, p3) = bezier_points(a, b);
            let u = solve_u(p0.0, p1.0, p2.0, p3.0, time);
            cubic(p0.1, p1.1, p2.1, p3.1, u)
        }
    }
}

impl Default for Property {
    fn default() -> Self {
        Property::new(0.0)
    }
}
