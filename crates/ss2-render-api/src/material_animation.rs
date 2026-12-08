//! What a shade material changes over time (RFC 0013 amendment 22, T04-070): the game's material modifiers
//! (`docs/re/mtr.md`, "Modifiers").
//!
//! Every frame the original evaluates each animating modifier of a material at the animation clock and writes the
//! result over the argument it names, replacing the stored value: a gradient over a colour, a float graph over a
//! texture offset, stretch or turn. The phase of a modifier is the clock modulo its period, divided by the period
//! (always 0 for a period of 0). A graph is read at `phase / stretch[0]` and its value multiplied by `stretch[1]`.
//!
//! [`ShadeAnimation::apply`] does this for the numbers the renderer draws a shade surface with ([`ShadeFrame`]),
//! [`WaterAnimation::apply`] for a water surface's waves, bump map and colour ([`WaterFrame`], T04-076) and
//! [`LayeredAnimation::apply`] for a layered ground's tilings (RFC 0013 amendment 23).

/// One value a shade material's modifier changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShadeTarget {
    /// The constant colour (`constant color`): a gradient's colour as stored RGBA.
    Colour,
    /// The add texture's colour (`illumination`): its RGB times its alpha.
    AddColour,
    /// A texture's offset along `u` (`axis` 0) or `v` (1).
    Offset {
        /// Which texture.
        layer: ShadeLayer,
        /// 0 for `u`, 1 for `v`.
        axis: u8,
    },
    /// A texture's stretch along `u` (`axis` 0) or `v` (1).
    Stretch {
        /// Which texture.
        layer: ShadeLayer,
        /// 0 for `u`, 1 for `v`.
        axis: u8,
    },
    /// The base texture's turn in degrees.
    Rotation,
}

/// One texture of a shade material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShadeLayer {
    /// The base texture (its mapping is [`ShadeAnimation::base`]).
    Base,
    /// A shade texture, `0` to `2` as in the material's list.
    Shade(u8),
    /// The add texture.
    Add,
}

/// What a modifier runs through over its cycle.
#[derive(Clone, Debug, PartialEq)]
pub enum MaterialCurve {
    /// A gradient: `(position 0 to 1, colour 0xAARRGGBB)` keys in rising order, blended linearly between them and held
    /// before the first and after the last.
    Gradient(Vec<(f32, u32)>),
    /// A float graph.
    Graph(GraphCurve),
}

/// A float graph (the game's `CGraph` classes): read at `phase / stretch[0]`, its value multiplied by `stretch[1]`.
#[derive(Clone, Debug, PartialEq)]
pub struct GraphCurve {
    /// The kind of curve.
    pub kind: GraphKind,
    /// The stretch along the phase, then along the value.
    pub stretch: [f32; 2],
    /// The control points `(x, y)`; at least one.
    pub points: Vec<[f32; 2]>,
}

/// The kinds of float graph.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GraphKind {
    /// Straight lines through the points, the points' span run through `frequency` times; the first point's value
    /// before it, the last's after it, the middle of the two at a vertical step.
    Linear {
        /// How many times the span is run through.
        frequency: f32,
    },
    /// One sine period from the first point's `x` to the second's: `y0 + (y1 - y0) sin(2 pi (x - x0) / (x1 - x0))`.
    Sine,
    /// From the first point's value straight to the second's, held outside them.
    Ramp,
    /// From the first point's value to the second's in `steps` equal jumps, at the start of each `1 / steps` of the
    /// span.
    Steps {
        /// The number of jumps.
        steps: i32,
    },
    /// A value drawn between the two points' values, a new one for each span of the points' width the phase moves
    /// on; `seed` is added to the span's number before drawing.
    Random {
        /// Picks the draws.
        seed: i32,
    },
    /// The first point's value.
    Value,
}

/// One animating modifier of a material: what it changes (`T`, a target of the material's class), its cycle and its
/// curve.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialTrack<T> {
    /// What it changes.
    pub target: T,
    /// The length of its cycle in seconds (0: always at the start).
    pub period: f32,
    /// What it runs through.
    pub curve: MaterialCurve,
}

/// One animating modifier of a shade material.
pub type ShadeTrack = MaterialTrack<ShadeTarget>;

impl<T> MaterialTrack<T> {
    /// A float graph's value at `time` (seconds of the animation clock); `None` for a gradient or a value that is not
    /// finite.
    pub fn number(&self, time: f64) -> Option<f32> {
        match &self.curve {
            MaterialCurve::Graph(g) => {
                Some(g.value(phase(time, self.period))).filter(|v| v.is_finite())
            }
            MaterialCurve::Gradient(_) => None,
        }
    }

    /// A gradient's colour (`0xAARRGGBB`) at `time`; `None` for a float graph or a gradient without keys.
    pub fn colour(&self, time: f64) -> Option<u32> {
        match &self.curve {
            MaterialCurve::Gradient(keys) => gradient(keys, phase(time, self.period)),
            MaterialCurve::Graph(_) => None,
        }
    }

    /// Whether its period and curve are finite and a graph has its points.
    pub fn is_valid(&self) -> bool {
        self.period.is_finite()
            && match &self.curve {
                MaterialCurve::Gradient(keys) => keys.iter().all(|(at, _)| at.is_finite()),
                MaterialCurve::Graph(g) => {
                    !g.points.is_empty()
                        && match g.kind {
                            GraphKind::Linear { frequency } => frequency.is_finite(),
                            _ => true,
                        }
                        && g.stretch.iter().all(|c| c.is_finite())
                        && g.points.iter().flatten().all(|c| c.is_finite())
                }
            }
    }
}

/// One value of a water material (`CWaterShaderArgs`, `mtr.md`) a modifier changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaterTarget {
    /// The colour (`constant color`, member `.1`): a gradient's colour as stored RGBA.
    Colour,
    /// One of a wave's numbers (`N wave height`, `length`, `direction`, `offset` for `N` = 1 to 4).
    Wave {
        /// Which wave, 0 to 3.
        wave: u8,
        /// Which of its numbers: 0 height, 1 length, 2 direction, 3 offset (the order of [`WaterFrame::waves`]).
        value: u8,
    },
    /// The bump map's stretch (`bump stretch U`, `V`), `axis` 0 for `u`, 1 for `v`.
    BumpStretch {
        /// 0 for `u`, 1 for `v`.
        axis: u8,
    },
    /// The bump map's offset (`bump offset U`, `V`).
    BumpOffset {
        /// 0 for `u`, 1 for `v`.
        axis: u8,
    },
    /// The bump map's turn in degrees (`bump rotation`).
    BumpRotation,
}

/// The numbers of a water surface that modifiers change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterFrame {
    /// The colour (stored RGBA, 0 to 1).
    pub colour: [f32; 4],
    /// The four waves' height, length, direction (degrees) and offset, as the material gives them.
    pub waves: [[f32; 4]; 4],
    /// The bump map's `[stretch u, stretch v, offset u, offset v]`.
    pub bump: [f32; 4],
    /// The bump map's turn in degrees.
    pub bump_rotation: f32,
}

/// The animating modifiers of a water material (RFC 0013 amendment 23), in the material's order: a later one over the
/// same value wins.
#[derive(Clone, Debug, PartialEq)]
pub struct WaterAnimation {
    /// The modifiers.
    pub tracks: Vec<MaterialTrack<WaterTarget>>,
}

impl WaterAnimation {
    /// Write the modifiers' values at `time` (seconds of the animation clock) over `frame`.
    pub fn apply(&self, time: f64, frame: &mut WaterFrame) {
        for track in &self.tracks {
            match track.target {
                WaterTarget::Colour => {
                    if let Some(c) = track.colour(time) {
                        frame.colour = stored(c);
                    }
                }
                target => {
                    let Some(v) = track.number(time) else {
                        continue;
                    };
                    match target {
                        WaterTarget::Wave { wave, value } => {
                            frame.waves[usize::from(wave & 3)][usize::from(value & 3)] = v;
                        }
                        WaterTarget::BumpStretch { axis } => frame.bump[usize::from(axis & 1)] = v,
                        WaterTarget::BumpOffset { axis } => {
                            frame.bump[2 + usize::from(axis & 1)] = v
                        }
                        WaterTarget::BumpRotation => frame.bump_rotation = v,
                        WaterTarget::Colour => {}
                    }
                }
            }
        }
    }

    /// Check that every number is finite and every graph has its points.
    pub fn is_valid(&self) -> bool {
        self.tracks.iter().all(MaterialTrack::is_valid)
    }
}

/// One tiling number of a layered (terrain) material a modifier changes (`N layer offset U`, `N shade stretch V`, ...).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayeredTarget {
    /// Which texture: 0 to 4 the layers, 5 and 6 the shades (the order of [`LayeredAnimation::apply`]'s tilings).
    pub texture: u8,
    /// Which number of its `[stretch u, stretch v, offset u, offset v]`.
    pub value: u8,
}

/// The animating modifiers of a layered (terrain) material (RFC 0013 amendment 23), in the material's order.
#[derive(Clone, Debug, PartialEq)]
pub struct LayeredAnimation {
    /// The modifiers.
    pub tracks: Vec<MaterialTrack<LayeredTarget>>,
}

impl LayeredAnimation {
    /// Write the modifiers' values at `time` over `tilings`: the five layers' then the two shades'
    /// `[stretch u, stretch v, offset u, offset v]`.
    pub fn apply(&self, time: f64, tilings: &mut [[f32; 4]; 7]) {
        for track in &self.tracks {
            if let Some(v) = track.number(time) {
                let t = track.target;
                if let Some(tiling) = tilings.get_mut(usize::from(t.texture)) {
                    tiling[usize::from(t.value & 3)] = v;
                }
            }
        }
    }

    /// Check that every number is finite and every graph has its points.
    pub fn is_valid(&self) -> bool {
        self.tracks.iter().all(MaterialTrack::is_valid)
    }
}

/// The animating modifiers of a shade material, with the base texture's own numbers (its mapping is rebuilt from them
/// when one of them changes).
#[derive(Clone, Debug, PartialEq)]
pub struct ShadeAnimation {
    /// In the material's order: a later one over the same target wins.
    pub tracks: Vec<ShadeTrack>,
    /// The base texture's stretch, offset and turn in degrees, as [`crate::scene_data::ShadeMaterial::mapping`] takes
    /// them.
    pub base: ([f32; 2], [f32; 2], f32),
}

/// The numbers of a shade surface that modifiers change, as the renderer draws them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadeFrame {
    /// The constant colour (stored RGBA, 0 to 1).
    pub colour: [f32; 4],
    /// The base texture's mapping ([`crate::scene_data::ShadeMaterial::base_uv`]).
    pub base_uv: [f32; 6],
    /// The shade textures' tiling, then the add texture's: `[stretch u, stretch v, offset u, offset v]`.
    pub layer_uv: [[f32; 4]; 4],
    /// The add texture's colour (RGB).
    pub add_colour: [f32; 3],
}

impl ShadeAnimation {
    /// Write the modifiers' values at `time` (seconds of the animation clock) over `frame`.
    pub fn apply(&self, time: f64, frame: &mut ShadeFrame) {
        let (mut scale, mut offset, mut degrees) = self.base;
        let mut base_moved = false;
        for track in &self.tracks {
            let phase = phase(time, track.period);
            match (&track.curve, track.target) {
                (MaterialCurve::Gradient(keys), ShadeTarget::Colour) => {
                    if let Some(c) = gradient(keys, phase) {
                        frame.colour = stored(c);
                    }
                }
                (MaterialCurve::Gradient(keys), ShadeTarget::AddColour) => {
                    if let Some(c) = gradient(keys, phase) {
                        let [r, g, b, a] = stored(c);
                        frame.add_colour = [r * a, g * a, b * a];
                    }
                }
                (MaterialCurve::Graph(graph), target) => {
                    let v = graph.value(phase);
                    if !v.is_finite() {
                        continue;
                    }
                    match target {
                        ShadeTarget::Offset { layer, axis } => match layer_slot(layer) {
                            None => {
                                offset[usize::from(axis & 1)] = v;
                                base_moved = true;
                            }
                            Some(i) => frame.layer_uv[i][2 + usize::from(axis & 1)] = v,
                        },
                        ShadeTarget::Stretch { layer, axis } => match layer_slot(layer) {
                            None => {
                                scale[usize::from(axis & 1)] = v;
                                base_moved = true;
                            }
                            Some(i) => frame.layer_uv[i][usize::from(axis & 1)] = v,
                        },
                        ShadeTarget::Rotation => {
                            degrees = v;
                            base_moved = true;
                        }
                        // A number cannot go over a colour.
                        ShadeTarget::Colour | ShadeTarget::AddColour => {}
                    }
                }
                // A colour cannot go over a number.
                (MaterialCurve::Gradient(_), _) => {}
            }
        }
        if base_moved {
            frame.base_uv = crate::scene_data::ShadeMaterial::mapping(scale, offset, degrees);
        }
    }

    /// Check that every number is finite and every graph has its points.
    pub fn is_valid(&self) -> bool {
        let (scale, offset, degrees) = self.base;
        scale.iter().chain(&offset).all(|c| c.is_finite())
            && degrees.is_finite()
            && self.tracks.iter().all(MaterialTrack::is_valid)
    }
}

/// Index into [`ShadeFrame::layer_uv`]; `None` for the base texture.
fn layer_slot(layer: ShadeLayer) -> Option<usize> {
    match layer {
        ShadeLayer::Base => None,
        ShadeLayer::Shade(i) => Some(usize::from(i.min(2))),
        ShadeLayer::Add => Some(3),
    }
}

/// `0xAARRGGBB` as stored RGBA, 0 to 1.
fn stored(c: u32) -> [f32; 4] {
    [16, 8, 0, 24].map(|s| ((c >> s) & 0xFF) as f32 / 255.0)
}

/// Where in its cycle of `period` seconds a modifier is at `time`: 0 to 1, always 0 for a period that is not above 0.
pub fn phase(time: f64, period: f32) -> f32 {
    if period.is_nan() || period <= 0.0 || !time.is_finite() {
        return 0.0;
    }
    let p = f64::from(period);
    (time.rem_euclid(p) / p) as f32
}

/// The colour of gradient `keys` at `phase`; `None` without keys.
pub fn gradient(keys: &[(f32, u32)], phase: f32) -> Option<u32> {
    let (first, last) = (keys.first()?, keys.last()?);
    if keys.len() == 1 || phase <= first.0 {
        return Some(first.1);
    }
    if phase >= last.0 {
        return Some(last.1);
    }
    let pair = keys.windows(2).find(|w| phase <= w[1].0)?;
    let (a, b) = (pair[0], pair[1]);
    let t = if b.0 > a.0 {
        (phase - a.0) / (b.0 - a.0)
    } else {
        1.0
    };
    let lerp = |shift: u32| {
        let (x, y) = (
            ((a.1 >> shift) & 0xFF) as f32,
            ((b.1 >> shift) & 0xFF) as f32,
        );
        ((x + (y - x) * t).round().clamp(0.0, 255.0) as u32) << shift
    };
    Some(lerp(24) | lerp(16) | lerp(8) | lerp(0))
}

impl GraphCurve {
    /// The graph's value at `phase` (0 to 1 of its modifier's cycle).
    pub fn value(&self, phase: f32) -> f32 {
        let [stretch_x, stretch_y] = self.stretch;
        let x = if stretch_x != 0.0 {
            phase / stretch_x
        } else {
            phase
        };
        let Some(&[x0, y0]) = self.points.first() else {
            return 0.0;
        };
        let [x1, y1] = self.points.get(1).copied().unwrap_or([x0, y0]);
        let span = x1 - x0;
        let v = match self.kind {
            GraphKind::Value => y0,
            GraphKind::Sine => {
                if span == 0.0 {
                    y0
                } else {
                    y0 + (y1 - y0) * (std::f32::consts::TAU * (x - x0) / span).sin()
                }
            }
            GraphKind::Ramp => {
                if x <= x0 || span == 0.0 {
                    y0
                } else if x >= x1 {
                    y1
                } else {
                    y0 + (x - x0) * (y1 - y0) / span
                }
            }
            GraphKind::Steps { steps } => {
                let n = steps.max(1) as f32;
                if span == 0.0 {
                    y0
                } else {
                    let jumps = ((x - x0) / (span / n)).trunc();
                    y0 + jumps * (y1 - y0) / n
                }
            }
            GraphKind::Random { seed } => {
                let draw = if span == 0.0 {
                    seed
                } else {
                    ((x - x0) / span + seed as f32).trunc() as i32
                };
                y0 + (y1 - y0) * random(draw)
            }
            GraphKind::Linear { frequency } => self.linear(x, frequency),
        };
        v * stretch_y
    }

    /// [`GraphKind::Linear`] at `x` (already divided by the stretch).
    fn linear(&self, x: f32, frequency: f32) -> f32 {
        let points = &self.points;
        let ([x0, y0], [xn, yn]) = (points[0], points[points.len() - 1]);
        if points.len() == 1 || x <= x0 {
            return y0;
        }
        if x >= xn {
            return yn;
        }
        let span = xn - x0;
        let run = (x - x0) * frequency;
        let x = x0 + run - (run / span).trunc() * span;
        for pair in points.windows(2) {
            let ([ax, ay], [bx, by]) = (pair[0], pair[1]);
            if x <= bx {
                return if ax == bx {
                    (ay + by) * 0.5
                } else {
                    by + (x - bx) * (ay - by) / (ax - bx)
                };
            }
        }
        0.0
    }
}

/// A number from 0 to below 1 picked by `draw`, the same for the same `draw`.
fn random(draw: i32) -> f32 {
    let mut z = (draw as u32 as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 40) as f32 / (1u64 << 24) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(kind: GraphKind, stretch: [f32; 2], points: &[[f32; 2]]) -> GraphCurve {
        GraphCurve {
            kind,
            stretch,
            points: points.to_vec(),
        }
    }

    #[test]
    fn the_phase_runs_from_0_to_1_over_the_period() {
        assert_eq!(phase(0.75, 3.0), 0.25);
        assert_eq!(phase(3.75, 3.0), 0.25);
        assert_eq!(phase(5.0, 0.0), 0.0);
        assert_eq!(phase(f64::NAN, 1.0), 0.0);
    }

    #[test]
    fn a_waterfalls_line_scrolls_from_0_to_minus_1() {
        // The `1_1_jungle` waterfall: `diffuse offset V` from 0 down to -1 over its cycle.
        let g = graph(
            GraphKind::Linear { frequency: 1.0 },
            [1.0, 1.0],
            &[[0.0, 0.0], [1.0, -1.0]],
        );
        assert_eq!(g.value(0.0), 0.0);
        assert_eq!(g.value(0.25), -0.25);
        assert_eq!(g.value(0.5), -0.5);
    }

    #[test]
    fn a_stretched_line_steps_through_a_flip_book() {
        // Points (0,0) (1,0) (1,1) (2,1): stretched by 1/8 along both, the value jumps by 1/8 at a vertical step.
        let g = graph(
            GraphKind::Linear { frequency: 1.0 },
            [0.125, 0.125],
            &[
                [0.0, 0.0],
                [1.0, 0.0],
                [1.0, 1.0],
                [2.0, 1.0],
                [2.0, 2.0],
                [3.0, 2.0],
            ],
        );
        assert_eq!(g.value(0.05), 0.0);
        assert_eq!(g.value(1.5 / 8.0), 0.125);
        assert_eq!(g.value(2.5 / 8.0), 0.25);
        assert_eq!(g.value(0.9), 0.25, "the last value after the last point");
    }

    #[test]
    fn a_sine_runs_one_period_between_its_points() {
        let g = graph(GraphKind::Sine, [1.0, 360.0], &[[0.0, 0.0], [1.0, 1.0]]);
        assert!(g.value(0.0).abs() < 1e-3);
        assert!((g.value(0.25) - 360.0).abs() < 1e-2);
        assert!((g.value(0.75) + 360.0).abs() < 1e-2);
    }

    #[test]
    fn a_ramp_holds_its_ends_and_steps_jump() {
        let ramp = graph(GraphKind::Ramp, [1.0, -1.0], &[[0.2, 0.0], [0.6, 1.0]]);
        assert_eq!(ramp.value(0.1), -0.0);
        assert!((ramp.value(0.4) + 0.5).abs() < 1e-6);
        assert_eq!(ramp.value(0.9), -1.0);
        let steps = graph(
            GraphKind::Steps { steps: 4 },
            [1.0, 1.0],
            &[[0.0, 0.0], [1.0, 1.0]],
        );
        assert_eq!(steps.value(0.1), 0.0);
        assert_eq!(steps.value(0.3), 0.25);
        assert_eq!(steps.value(0.99), 0.75);
    }

    #[test]
    fn a_random_graph_draws_a_new_value_per_span_between_its_values() {
        let g = graph(
            GraphKind::Random { seed: 0 },
            [1.0, 2.0],
            &[[0.0, -0.15], [0.1, 0.15]],
        );
        let values: Vec<f32> = (0..10).map(|i| g.value(i as f32 / 10.0 + 0.05)).collect();
        assert!(values.iter().all(|v| (-0.3..0.3).contains(v)), "{values:?}");
        assert_eq!(g.value(0.01), g.value(0.09), "the same within a span");
        assert!(values.windows(2).any(|w| w[0] != w[1]), "{values:?}");
    }

    #[test]
    fn a_gradient_and_graphs_write_over_the_frame() {
        let anim = ShadeAnimation {
            tracks: vec![
                ShadeTrack {
                    target: ShadeTarget::Colour,
                    period: 2.0,
                    curve: MaterialCurve::Gradient(vec![(0.0, 0xFF00_0000), (1.0, 0xFFFF_FFFF)]),
                },
                ShadeTrack {
                    target: ShadeTarget::Offset {
                        layer: ShadeLayer::Base,
                        axis: 1,
                    },
                    period: 4.0,
                    curve: MaterialCurve::Graph(graph(
                        GraphKind::Ramp,
                        [1.0, 1.0],
                        &[[0.0, 0.0], [1.0, 1.0]],
                    )),
                },
                ShadeTrack {
                    target: ShadeTarget::Offset {
                        layer: ShadeLayer::Shade(1),
                        axis: 0,
                    },
                    period: 1.0,
                    curve: MaterialCurve::Graph(graph(GraphKind::Value, [1.0, 1.0], &[[0.0, 0.5]])),
                },
                ShadeTrack {
                    target: ShadeTarget::AddColour,
                    period: 1.0,
                    curve: MaterialCurve::Gradient(vec![(0.0, 0x80FF_0000)]),
                },
            ],
            base: ([2.0, 2.0], [0.0, 0.0], 0.0),
        };
        assert!(anim.is_valid());
        let mut frame = ShadeFrame {
            colour: [0.5; 4],
            base_uv: [2.0, 0.0, 0.0, 0.0, 2.0, 0.0],
            layer_uv: [[1.0, 1.0, 0.0, 0.0]; 4],
            add_colour: [0.0; 3],
        };
        anim.apply(5.0, &mut frame);
        assert!((frame.colour[0] - 128.0 / 255.0).abs() < 1e-6, "{frame:?}");
        assert_eq!(
            frame.base_uv,
            crate::scene_data::ShadeMaterial::mapping([2.0, 2.0], [0.0, 0.25], 0.0)
        );
        assert_eq!(frame.layer_uv[1], [1.0, 1.0, 0.5, 0.0]);
        assert_eq!(frame.layer_uv[0], [1.0, 1.0, 0.0, 0.0]);
        let half = 128.0 / 255.0;
        assert_eq!(frame.add_colour, [half, 0.0, 0.0]);
    }

    #[test]
    fn a_rivers_waves_travel_and_its_bump_map_scrolls() {
        // `1_2_ApproachingVillage`'s river: `1 wave offset` ramps 0 to 1 over 5 s, `bump offset V` 0 to -1 over 30 s.
        let ramp = |to: f32| {
            MaterialCurve::Graph(graph(GraphKind::Ramp, [1.0, 1.0], &[[0.0, 0.0], [1.0, to]]))
        };
        let anim = WaterAnimation {
            tracks: vec![
                MaterialTrack {
                    target: WaterTarget::Wave { wave: 0, value: 3 },
                    period: 5.0,
                    curve: ramp(1.0),
                },
                MaterialTrack {
                    target: WaterTarget::BumpOffset { axis: 1 },
                    period: 30.0,
                    curve: ramp(-1.0),
                },
                MaterialTrack {
                    target: WaterTarget::Colour,
                    period: 1.0,
                    curve: MaterialCurve::Gradient(vec![(0.0, 0xFF00_00FF)]),
                },
            ],
        };
        assert!(anim.is_valid());
        let mut frame = WaterFrame {
            colour: [0.5; 4],
            waves: [[0.15, 1.0, 0.0, 0.0]; 4],
            bump: [2.0, 2.0, 0.0, 0.0],
            bump_rotation: 0.0,
        };
        anim.apply(7.5, &mut frame);
        assert_eq!(frame.waves[0], [0.15, 1.0, 0.0, 0.5]);
        assert_eq!(frame.waves[1], [0.15, 1.0, 0.0, 0.0]);
        assert_eq!(frame.bump, [2.0, 2.0, 0.0, -0.25]);
        assert_eq!(frame.colour, [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn a_layered_grounds_tilings_scroll_and_the_rest_stay() {
        let anim = LayeredAnimation {
            tracks: vec![MaterialTrack {
                target: LayeredTarget {
                    texture: 1,
                    value: 3,
                },
                period: 1.0,
                curve: MaterialCurve::Graph(graph(
                    GraphKind::Linear { frequency: 1.0 },
                    [1.0, 1.0],
                    &[[0.0, 0.0], [1.0, 1.0]],
                )),
            }],
        };
        assert!(anim.is_valid());
        let mut tilings = [[1.0, 1.0, 0.0, 0.0]; 7];
        anim.apply(2.25, &mut tilings);
        assert_eq!(tilings[1], [1.0, 1.0, 0.0, 0.25]);
        assert_eq!(tilings[0], [1.0, 1.0, 0.0, 0.0]);
        let bad = LayeredAnimation {
            tracks: vec![MaterialTrack {
                target: LayeredTarget {
                    texture: 0,
                    value: 0,
                },
                period: f32::NAN,
                curve: MaterialCurve::Gradient(Vec::new()),
            }],
        };
        assert!(!bad.is_valid());
    }
}
