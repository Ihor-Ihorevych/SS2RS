//! Evaluating the effect files' graphs and colour gradients.
//!
//! A [`GraphHolder`] is a constant unless a graph replaces it (`docs/re/pfx.md`). The graph rules here are the engine's
//! (read in the decompiled `Engine.dll`, the graph classes' value functions):
//!
//! * the input is divided by the graph's **x stretch** (`CGraph.8`) and the output multiplied by its **y stretch**
//!   (`CGraph.7`);
//! * a **linear** graph holds its first point's value before the first point and its last point's value after the last
//!   one, and is linear between neighbouring points (two points at the same x give their mean);
//! * a **value** graph is its one point's value;
//! * a **sine** graph swings from its first point's value towards its second's: `y0 + (y1 - y0) sin(2 pi (x - x0) /
//!   (x1 - x0))`;
//! * a **step-up** and a **step-down** graph (one function in the engine) hold `y0` before `x0`, `y1` from `x1` on and
//!   are linear between;
//! * a **random** graph is a value between its two points' values, drawn from the integer part of the input (the engine
//!   seeds its random table with it, so the same input gives the same value; the table itself is this crate's own).
//!
//! A [`Gradient`] is a list of colour keys over 0 to 1: the first key's colour before it, the last's after it, linear
//! per channel between neighbours.

use ss2_format_fx::graph::{Graph, GraphHolder, GraphKind};
use ss2_format_fx::pfx::Gradient;

/// The value of `holder` at `x`.
pub fn sample(holder: &GraphHolder, x: f32) -> f32 {
    match &holder.graph {
        None => holder.value,
        Some(g) => sample_graph(g, x),
    }
}

/// The largest value `holder` takes: the constant, or the largest control point of the graph (the engine's own rule:
/// the points as stored, the y stretch not applied).
pub fn max_value(holder: &GraphHolder) -> f32 {
    match &holder.graph {
        None => holder.value,
        Some(g) => g.points.iter().map(|p| p.y).fold(-3.0e38, f32::max),
    }
}

fn x_stretch(g: &Graph) -> f32 {
    let s = g.common.member_8;
    if s.is_finite() && s != 0.0 { s } else { 1.0 }
}

/// The value of graph `g` at `x` (module documentation).
pub fn sample_graph(g: &Graph, x: f32) -> f32 {
    let y_stretch = g.common.member_7;
    let x = x / x_stretch(g);
    let p = &g.points;
    let Some(first) = p.first() else {
        return 0.0;
    };
    let raw = match g.kind {
        GraphKind::Value => first.y,
        GraphKind::Linear => {
            let last = p[p.len() - 1];
            if p.len() == 1 || x <= first.x {
                first.y
            } else if x >= last.x {
                last.y
            } else {
                let i = p
                    .iter()
                    .position(|q| x <= q.x)
                    .unwrap_or(p.len() - 1)
                    .max(1);
                let (a, b) = (p[i - 1], p[i]);
                if a.x == b.x {
                    (a.y + b.y) * 0.5
                } else {
                    a.y + (x - a.x) * (b.y - a.y) / (b.x - a.x)
                }
            }
        }
        GraphKind::Sine => {
            let b = p.get(1).copied().unwrap_or(*first);
            let span = b.x - first.x;
            if span == 0.0 {
                first.y
            } else {
                first.y + (b.y - first.y) * (std::f32::consts::TAU * (x - first.x) / span).sin()
            }
        }
        GraphKind::StepUp | GraphKind::StepDown => {
            let b = p.get(1).copied().unwrap_or(*first);
            if x < first.x {
                first.y
            } else if x >= b.x {
                b.y
            } else {
                first.y + (x - first.x) * (b.y - first.y) / (b.x - first.x)
            }
        }
        GraphKind::Random => {
            let b = p.get(1).copied().unwrap_or(*first);
            first.y + (b.y - first.y) * hashed_unit(x.trunc() as i32)
        }
    };
    raw * y_stretch
}

/// A value in `[0, 1)` that depends only on `seed`.
pub(crate) fn hashed_unit(seed: i32) -> f32 {
    let mut z = (seed as u32 as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 40) as f32 / (1u64 << 24) as f32
}

/// The four channels of an `0xAARRGGBB` colour as `[r, g, b, a]` in 0 to 1.
pub fn argb_to_rgba(c: u32) -> [f32; 4] {
    let ch = |shift: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
    [ch(16), ch(8), ch(0), ch(24)]
}

/// The colour of `gradient` at `t`, `[r, g, b, a]` in 0 to 1 (module documentation). An empty gradient is opaque white.
pub fn gradient_color(gradient: &Gradient, t: f32) -> [f32; 4] {
    let k = &gradient.keys;
    let Some(first) = k.first() else {
        return [1.0; 4];
    };
    let last = k[k.len() - 1];
    if k.len() == 1 || t <= first.position {
        return argb_to_rgba(first.color);
    }
    if t >= last.position {
        return argb_to_rgba(last.color);
    }
    let i = k
        .iter()
        .position(|q| t <= q.position)
        .unwrap_or(k.len() - 1)
        .max(1);
    let (a, b) = (k[i - 1], k[i]);
    let span = b.position - a.position;
    let f = if span > 0.0 {
        (t - a.position) / span
    } else {
        1.0
    };
    let (ca, cb) = (argb_to_rgba(a.color), argb_to_rgba(b.color));
    std::array::from_fn(|c| ca[c] + (cb[c] - ca[c]) * f)
}

#[cfg(test)]
pub(crate) mod tests_support {
    use ss2_format_fx::graph::{ControlPoint, Graph, GraphCommon, GraphKind};

    /// A graph of `kind` through `points`, x stretch `sx`, y stretch `sy`.
    pub(crate) fn graph(kind: GraphKind, points: &[(f32, f32)], sx: f32, sy: f32) -> Graph {
        Graph {
            kind,
            points: points.iter().map(|&(x, y)| ControlPoint { x, y }).collect(),
            common: GraphCommon {
                member_7: sy,
                member_8: sx,
                kind_code: 3,
                member_10: 0,
                member_11: 0,
                member_12: 0.0,
            },
            linear_member_1: None,
            random_member_3: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use ss2_format_fx::pfx::ColorKey;

    use super::tests_support::graph;
    use super::*;

    #[test]
    fn a_constant_holder_is_its_value() {
        let h = GraphHolder {
            value: 2.5,
            graph: None,
        };
        assert_eq!(sample(&h, 0.0), 2.5);
        assert_eq!(sample(&h, 7.0), 2.5);
        assert_eq!(max_value(&h), 2.5);
    }

    #[test]
    fn a_linear_graph_is_clamped_outside_and_linear_between_points() {
        let g = graph(
            GraphKind::Linear,
            &[(0.0, 0.0), (0.5, 10.0), (1.0, 4.0)],
            1.0,
            1.0,
        );
        assert_eq!(sample_graph(&g, -1.0), 0.0);
        assert_eq!(sample_graph(&g, 0.25), 5.0);
        assert_eq!(sample_graph(&g, 0.5), 10.0);
        assert!((sample_graph(&g, 0.75) - 7.0).abs() < 1e-6);
        assert_eq!(sample_graph(&g, 2.0), 4.0);
        // The stretches: x is divided, y multiplied.
        let s = graph(GraphKind::Linear, &[(0.0, 0.0), (1.0, 1.0)], 2.0, 3.0);
        assert!((sample_graph(&s, 1.0) - 1.5).abs() < 1e-6);
        let h = GraphHolder {
            value: 99.0,
            graph: Some(g),
        };
        assert_eq!(max_value(&h), 10.0);
    }

    #[test]
    fn a_vertical_step_takes_the_lower_segment_at_its_x() {
        let g = graph(
            GraphKind::Linear,
            &[(0.0, 0.0), (0.5, 2.0), (0.5, 4.0), (1.0, 4.0)],
            1.0,
            1.0,
        );
        assert_eq!(sample_graph(&g, 0.5), 2.0);
        assert_eq!(sample_graph(&g, 0.5001), 4.0);
    }

    #[test]
    fn sine_step_value_and_random_graphs() {
        let s = graph(GraphKind::Sine, &[(0.0, 1.0), (1.0, 3.0)], 1.0, 1.0);
        assert!((sample_graph(&s, 0.0) - 1.0).abs() < 1e-6);
        assert!((sample_graph(&s, 0.25) - 3.0).abs() < 1e-5);
        assert!((sample_graph(&s, 0.75) - -1.0).abs() < 1e-5);
        let st = graph(GraphKind::StepUp, &[(0.2, 0.0), (0.4, 1.0)], 1.0, 2.0);
        assert_eq!(sample_graph(&st, 0.0), 0.0);
        assert!((sample_graph(&st, 0.3) - 1.0).abs() < 1e-6);
        assert_eq!(sample_graph(&st, 0.9), 2.0);
        let v = graph(GraphKind::Value, &[(0.0, 7.0)], 1.0, 0.5);
        assert_eq!(sample_graph(&v, 123.0), 3.5);
        let r = graph(GraphKind::Random, &[(0.0, 2.0), (1.0, 4.0)], 1.0, 1.0);
        let a = sample_graph(&r, 3.2);
        assert!((2.0..4.0).contains(&a));
        assert_eq!(
            a,
            sample_graph(&r, 3.9),
            "the same integer part, the same value"
        );
    }

    #[test]
    fn gradients_interpolate_per_channel() {
        let g = Gradient {
            keys: vec![
                ColorKey {
                    position: 0.0,
                    color: 0xFF00_0000,
                },
                ColorKey {
                    position: 0.5,
                    color: 0x80FF_0000,
                },
                ColorKey {
                    position: 1.0,
                    color: 0x0000_00FF,
                },
            ],
        };
        assert_eq!(gradient_color(&g, -1.0), [0.0, 0.0, 0.0, 1.0]);
        let mid = gradient_color(&g, 0.25);
        assert!((mid[0] - 0.5).abs() < 1e-6 && (mid[3] - (1.0 + 128.0 / 255.0) / 2.0).abs() < 1e-6);
        assert_eq!(gradient_color(&g, 1.0), [0.0, 0.0, 1.0, 0.0]);
        assert_eq!(gradient_color(&Gradient { keys: vec![] }, 0.3), [1.0; 4]);
        assert_eq!(argb_to_rgba(0xFF85_8585)[3], 1.0);
    }
}
