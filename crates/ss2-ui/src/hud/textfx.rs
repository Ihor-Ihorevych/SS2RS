//! The text effects of the HUD's lines (`*.tfx`, T10-058): how a line's place, size and colour change while it is up.
//!
//! **From the original** (`CTextInQueue::Render` and the effect classes): a configuration has three times, the seconds
//! of the appearing state, of the held state and of the disappearing state. At `t` seconds into a line the state and
//! the progress within it are found (`t / in` while appearing, `(t - in) / hold` held, `(t - in - hold) / out` while
//! disappearing, 1 after the end). Every effect of the configuration has four graphs: one for each state, evaluated at
//! the progress, and a fourth evaluated at the progress of the whole line (`t` over the total); their product is the
//! effect's **power**. The effects change the line in order, each by its power `p`:
//!
//! * blend: the colour becomes the blend of two colours at `p` (transparent white to opaque white in the retail files);
//! * stretch: the size is multiplied by the blend of two factors at `p` (one for the width, one for the height);
//! * move: the place goes from where it is towards a target place by `p` of the way.
//!
//! A line whose `t` is negative or past the total is not drawn. A configuration without effects changes nothing: the
//! conversation lines of the original neither fade nor move.
//!
//! **Per-letter effects** (`CTextInQueue::Render`): each letter is evaluated as the line is, but with its own time
//! `t - i * delay`, where `i` is the letter's place in the whole text (spaces and newlines count). A letter whose time
//! has not come is at the start of the appearing state. The whole-line graph is read at the line's progress less
//! `i * delay / total`. A size effect scales the letter about its own centre; a screen offset effect draws it away
//! from its place by what the power lacks to 1; a turn (`ChangeLeftWeapon.tfx` before the patches, and a mod's) adds the blend of two angles at the power, clockwise
//! about the letter's centre, after its size. The pickup line's ripple is such a size effect.
//!
//! **Stand-ins**: the random place a letter flies in from is our own (the original seeds it anew each run), and a line
//! is not kept for the letters' delays past its own end (its blend has made it transparent by then). This crate does
//! not read files: `ss2-app` turns the decoded `.tfx` into these types.

/// How a graph is read (the engine's rules, as in `ss2-particles`' `curve`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurveKind {
    /// One value.
    Value,
    /// Straight between the points, the first value before and the last value after.
    Linear,
    /// A sine from the first point's value towards the second's.
    Sine,
    /// The first value before the first point, the second from the second point on, straight between.
    Step,
}

/// A graph of a text effect.
#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    /// How it is read.
    pub kind: CurveKind,
    /// The control points `(x, y)`.
    pub points: Vec<(f32, f32)>,
    /// The input is divided by this (`CGraph.8`).
    pub x_stretch: f32,
    /// The output is multiplied by this (`CGraph.7`).
    pub y_stretch: f32,
}

impl Curve {
    /// A graph that is always `v`.
    pub fn constant(v: f32) -> Self {
        Self {
            kind: CurveKind::Value,
            points: vec![(0.0, v)],
            x_stretch: 1.0,
            y_stretch: 1.0,
        }
    }

    /// The value at `x`.
    pub fn sample(&self, x: f32) -> f32 {
        let Some(&first) = self.points.first() else {
            return 0.0;
        };
        let stretch = if self.x_stretch.is_finite() && self.x_stretch != 0.0 {
            self.x_stretch
        } else {
            1.0
        };
        let x = x / stretch;
        let second = self.points.get(1).copied().unwrap_or(first);
        let raw = match self.kind {
            CurveKind::Value => first.1,
            CurveKind::Linear => {
                let last = self.points[self.points.len() - 1];
                if self.points.len() == 1 || x <= first.0 {
                    first.1
                } else if x >= last.0 {
                    last.1
                } else {
                    let i = self
                        .points
                        .iter()
                        .position(|q| x <= q.0)
                        .unwrap_or(self.points.len() - 1)
                        .max(1);
                    let (a, b) = (self.points[i - 1], self.points[i]);
                    if a.0 == b.0 {
                        (a.1 + b.1) * 0.5
                    } else {
                        a.1 + (x - a.0) * (b.1 - a.1) / (b.0 - a.0)
                    }
                }
            }
            CurveKind::Sine => {
                let span = second.0 - first.0;
                if span == 0.0 {
                    first.1
                } else {
                    first.1
                        + (second.1 - first.1)
                            * (std::f32::consts::TAU * (x - first.0) / span).sin()
                }
            }
            CurveKind::Step => {
                if x < first.0 {
                    first.1
                } else if x >= second.0 {
                    second.1
                } else {
                    first.1 + (x - first.0) * (second.1 - first.1) / (second.0 - first.0)
                }
            }
        };
        raw * self.y_stretch
    }
}

/// What an effect does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PartKind {
    /// The colour, `[r, g, b, a]`, between `from` (power 0) and `to` (power 1).
    Blend {
        /// The colour at power 0.
        from: [f32; 4],
        /// The colour at power 1.
        to: [f32; 4],
    },
    /// The size multiplied by `x0` to `x1` across and `y0` to `y1` down, by the power.
    Stretch([f32; 4]),
    /// The place moved towards this one (canvas units) by the power.
    Move([f32; 2]),
}

/// One effect of a configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// What it does.
    pub kind: PartKind,
    /// The graphs of the appearing, held and disappearing states, and of the whole line's progress.
    pub curves: [Curve; 4],
}

/// The edge of the canvas a letter flies in from (`TextSide`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// From a canvas height above.
    Top,
    /// From a canvas height below.
    Bottom,
    /// From a canvas width to the left.
    Left,
    /// From a canvas width to the right.
    Right,
    /// From a point of its own for each letter, a canvas away along one axis.
    Random,
}

/// What a per-letter effect does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LetterKind {
    /// The letter's size multiplied by `x0` to `x1` across and `y0` to `y1` down, by the power.
    Size([f32; 4]),
    /// The letter drawn away from its place, towards the side, by what the power lacks to 1.
    Appear(Side),
    /// The letter turned by the first to the second angle (degrees, clockwise), by the power.
    Turn([f32; 2]),
}

/// One per-letter effect of a configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct LetterPart {
    /// Seconds each letter is behind the one before it.
    pub delay: f32,
    /// What it does.
    pub kind: LetterKind,
    /// The graphs of the appearing, held and disappearing states, and of the whole line's progress.
    pub curves: [Curve; 4],
}

/// What the per-letter effects do to one letter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LetterState {
    /// Its width and height, as factors, about its own centre.
    pub scale: [f32; 2],
    /// How far from its place it is drawn, in the units of whoever draws it (canvas units from
    /// [`TextFx::letter`]).
    pub offset: [f32; 2],
    /// Its turn about its own centre, radians clockwise.
    pub turn: f32,
}

impl LetterState {
    /// A letter no effect changes.
    pub const PLAIN: Self = Self {
        scale: [1.0, 1.0],
        offset: [0.0, 0.0],
        turn: 0.0,
    };
}

/// Where a letter that flies in from `side` starts, canvas units from its place.
fn start_of(side: Side, letter: usize) -> [f32; 2] {
    use super::metrics::{HUD_H, HUD_W};
    match side {
        Side::Top => [0.0, -HUD_H],
        Side::Bottom => [0.0, HUD_H],
        Side::Left => [-HUD_W, 0.0],
        Side::Right => [HUD_W, 0.0],
        Side::Random => {
            let mut h = (letter as u32).wrapping_add(1).wrapping_mul(0x9E37_79B9);
            h ^= h >> 16;
            h = h.wrapping_mul(0x85EB_CA6B);
            h ^= h >> 13;
            let sx = if h & 1 == 0 { -1.0 } else { 1.0 };
            let sy = if h & 2 == 0 { -1.0 } else { 1.0 };
            let along = ((h >> 8) & 0xFFFF) as f32 / 65535.0;
            if h & 4 == 0 {
                [sx * HUD_W, sy * HUD_H * along]
            } else {
                [sx * HUD_W * along, sy * HUD_H]
            }
        }
    }
}

/// Which font a configuration names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FxFont {
    /// `SeriousZurich_HD`, the counters' font.
    Numbers,
    /// `SeriousVerdana_HD`, the messages' font.
    Messages,
}

/// A text effect configuration (`CTextEffectConfiguration`), as the HUD needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct TextFx {
    /// Seconds appearing, held and disappearing.
    pub timing: [f32; 3],
    /// Where the line is centred, canvas units.
    pub position: (f32, f32),
    /// The width of the box the text wraps in, canvas units.
    pub box_width: f32,
    /// The font and its scale (a fraction of the font's pixel size).
    pub font: FxFont,
    /// The font's own scale.
    pub scale: f32,
    /// The text colour before the effects, `[r, g, b, a]`.
    pub color: [f32; 4],
    /// The shadow colour (alpha 0: none).
    pub shadow: [f32; 4],
    /// The colour of the box behind the text (alpha 0: none).
    pub background: [f32; 4],
    /// The effects, in order.
    pub parts: Vec<Part>,
    /// The per-letter effects, in order.
    pub letters: Vec<LetterPart>,
}

/// A line's place, size and colour at some moment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FxState {
    /// Where it is centred, canvas units.
    pub position: (f32, f32),
    /// The font scale the line is wrapped at: the configuration's own.
    pub scale: f32,
    /// The factors the effects stretch it by about its place, across and down.
    pub stretch: [f32; 2],
    /// The text colour with its alpha.
    pub color: [f32; 4],
}

impl TextFx {
    /// Seconds from the line's start to its end (`GetDuration`).
    pub fn duration(&self) -> f32 {
        self.timing.iter().sum()
    }

    /// The line `t` seconds after it started; `None` when it is not drawn (before its start or after its end).
    /// `repeat` holds a line whose time is past the end as at the start of its held state (a conversation line stays
    /// for as long as its script says).
    pub fn at(&self, t: f32, repeat: bool) -> Option<FxState> {
        let total = self.duration();
        let t = self.time(t, repeat);
        if !t.is_finite() || t < 0.0 || t > total {
            return None;
        }
        let whole = self.whole(t);
        let (state, progress) = self.state(t);
        let mut out = FxState {
            position: self.position,
            scale: self.scale,
            stretch: [1.0, 1.0],
            color: self.color,
        };
        for part in &self.parts {
            let p = part.curves[state].sample(progress) * part.curves[3].sample(whole);
            match part.kind {
                PartKind::Blend { from, to } => {
                    for ((o, f), t) in out.color.iter_mut().zip(from).zip(to) {
                        *o = f + (t - f) * p;
                    }
                }
                PartKind::Stretch([x0, x1, y0, y1]) => {
                    out.stretch[0] *= x0 + (x1 - x0) * p;
                    out.stretch[1] *= y0 + (y1 - y0) * p;
                }
                PartKind::Move(target) => {
                    out.position.0 += (target[0] - out.position.0) * p;
                    out.position.1 += (target[1] - out.position.1) * p;
                }
            }
        }
        Some(out)
    }

    /// The line's time `t` after its start, a repeating line folded back into its held state.
    fn time(&self, t: f32, repeat: bool) -> f32 {
        let [fade_in, hold, _] = self.timing;
        let held_end = fade_in + hold;
        if repeat && t > held_end {
            if hold > 0.0 {
                return fade_in + (t - fade_in) % hold;
            }
            return held_end;
        }
        t
    }

    /// The progress of the whole line at `t`.
    fn whole(&self, t: f32) -> f32 {
        let total = self.duration();
        if total > 0.0 && t < total {
            t / total
        } else {
            1.0
        }
    }

    /// The state at `t` (0 appearing, 1 held, 2 disappearing) and the progress in it.
    fn state(&self, t: f32) -> (usize, f32) {
        let [fade_in, hold, fade_out] = self.timing;
        let held_end = fade_in + hold;
        if t < fade_in {
            (0, (t / fade_in).max(0.0))
        } else if t < held_end {
            (1, (t - fade_in) / (held_end - fade_in))
        } else if t >= self.duration() || fade_out <= 0.0 {
            (2, 1.0)
        } else {
            (2, (t - held_end) / fade_out)
        }
    }

    /// What the per-letter effects do to letter `i` of the text `t` seconds after the line started.
    pub fn letter(&self, i: usize, t: f32, repeat: bool) -> LetterState {
        let mut out = LetterState::PLAIN;
        let total = self.duration();
        let t = self.time(t, repeat);
        for part in &self.letters {
            let behind = i as f32 * part.delay;
            let (state, progress) = self.state(t - behind);
            let whole = self.whole(t) - if total > 0.0 { behind / total } else { 0.0 };
            let p = part.curves[state].sample(progress) * part.curves[3].sample(whole);
            match part.kind {
                LetterKind::Size([x0, x1, y0, y1]) => {
                    out.scale[0] *= x0 + (x1 - x0) * p;
                    out.scale[1] *= y0 + (y1 - y0) * p;
                }
                LetterKind::Appear(side) => {
                    let start = start_of(side, i);
                    out.offset[0] += start[0] * (1.0 - p);
                    out.offset[1] += start[1] * (1.0 - p);
                }
                LetterKind::Turn([from, to]) => {
                    out.turn += (from + (to - from) * p).to_radians();
                }
            }
        }
        out
    }
}

/// The text effects the HUD uses, when `ss2-app` could read them (without them the HUD keeps its stand-in fades).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextEffects {
    /// `ItemPicked.tfx`.
    pub pickup: Option<TextFx>,
    /// `ExtraLife.tfx`.
    pub extra_life: Option<TextFx>,
    /// `ChangeLeftWeapon.tfx`.
    pub choose_left: Option<TextFx>,
    /// The three conversation files: the player's, a puppet's and Netricsa's.
    pub player: Option<TextFx>,
    /// See `player`.
    pub puppet: Option<TextFx>,
    /// See `player`.
    pub netricsa: Option<TextFx>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(from: f32, to: f32, at: f32) -> Curve {
        Curve {
            kind: CurveKind::Step,
            points: vec![(0.0, from), (at, to)],
            x_stretch: 1.0,
            y_stretch: 1.0,
        }
    }

    fn fx(parts: Vec<Part>) -> TextFx {
        TextFx {
            timing: [1.0, 2.0, 1.0],
            position: (100.0, 200.0),
            box_width: 400.0,
            font: FxFont::Numbers,
            scale: 0.5,
            color: [1.0; 4],
            shadow: [0.0, 0.0, 0.0, 1.0],
            background: [0.0; 4],
            parts,
            letters: Vec::new(),
        }
    }

    fn fade() -> Part {
        Part {
            kind: PartKind::Blend {
                from: [1.0, 1.0, 1.0, 0.0],
                to: [1.0; 4],
            },
            curves: [
                step(0.0, 1.0, 1.0),
                Curve::constant(1.0),
                step(1.0, 0.0, 1.0),
                Curve::constant(1.0),
            ],
        }
    }

    #[test]
    fn a_blend_fades_in_holds_and_fades_out() {
        let f = fx(vec![fade()]);
        let a = |t: f32| f.at(t, false).unwrap().color[3];
        assert_eq!(a(0.0), 0.0);
        assert!((a(0.5) - 0.5).abs() < 1e-5);
        assert_eq!(a(1.0), 1.0);
        assert_eq!(a(2.5), 1.0);
        assert!((a(3.5) - 0.5).abs() < 1e-5);
        assert_eq!(a(4.0), 0.0);
    }

    #[test]
    fn nothing_is_drawn_before_the_start_or_after_the_end() {
        let f = fx(vec![fade()]);
        assert!(f.at(-0.1, false).is_none());
        assert!(f.at(4.1, false).is_none());
        assert!(f.at(4.0, false).is_some());
    }

    #[test]
    fn a_configuration_without_effects_changes_nothing() {
        let f = fx(Vec::new());
        let s = f.at(0.0, false).unwrap();
        assert_eq!(s.position, (100.0, 200.0));
        assert_eq!(s.scale, 0.5);
        assert_eq!(s.color, [1.0; 4]);
        assert_eq!(f.at(3.9, false).unwrap().color, [1.0; 4]);
    }

    #[test]
    fn a_move_goes_towards_its_target_by_the_power() {
        let mut part = fade();
        part.kind = PartKind::Move([100.0, 100.0]);
        let f = fx(vec![part]);
        // Halfway through the appearing state the power is a half: halfway from y = 200 to 100.
        let s = f.at(0.5, false).unwrap();
        assert_eq!(s.position.0, 100.0);
        assert!((s.position.1 - 150.0).abs() < 1e-4);
    }

    #[test]
    fn a_stretch_has_its_own_factors_across_and_down() {
        let mut part = fade();
        part.kind = PartKind::Stretch([0.0, 0.8, 0.5, 2.0]);
        let f = fx(vec![part]);
        assert_eq!(f.at(0.0, false).unwrap().stretch, [0.0, 0.5]);
        let held = f.at(2.0, false).unwrap();
        assert_eq!(held.stretch, [0.8, 2.0]);
        assert_eq!(held.scale, 0.5, "the text is wrapped at its own scale");
    }

    fn size(delay: f32) -> LetterPart {
        LetterPart {
            delay,
            kind: LetterKind::Size([0.0, 1.0, 0.0, 2.0]),
            curves: [
                step(0.0, 1.0, 1.0),
                Curve::constant(1.0),
                step(1.0, 0.0, 1.0),
                Curve::constant(1.0),
            ],
        }
    }

    #[test]
    fn each_letter_is_behind_the_one_before_by_the_delay() {
        let mut f = fx(Vec::new());
        f.letters = vec![size(0.25)];
        // At half a second the first letter is half grown, the third has not started, each with its own factors.
        assert_eq!(f.letter(0, 0.5, false).scale, [0.5, 1.0]);
        assert_eq!(f.letter(1, 0.5, false).scale, [0.25, 0.5]);
        assert_eq!(f.letter(2, 0.5, false).scale, [0.0, 0.0]);
        assert_eq!(f.letter(8, 0.5, false).scale, [0.0, 0.0]);
        // Held, all are whole.
        assert_eq!(f.letter(2, 2.0, false).scale, [1.0, 2.0]);
    }

    #[test]
    fn a_letter_reads_the_whole_line_graph_behind_by_its_delay() {
        let mut f = fx(Vec::new());
        let mut part = size(1.0);
        part.curves = std::array::from_fn(|_| Curve::constant(1.0));
        part.curves[3] = Curve {
            kind: CurveKind::Linear,
            points: vec![(0.0, 0.0), (1.0, 1.0)],
            x_stretch: 1.0,
            y_stretch: 1.0,
        };
        f.letters = vec![part];
        assert_eq!(f.letter(0, 2.0, false).scale[0], 0.5);
        assert_eq!(f.letter(1, 2.0, false).scale[0], 0.25);
    }

    #[test]
    fn a_letter_flies_in_from_its_side_by_what_the_power_lacks() {
        let mut f = fx(Vec::new());
        let mut part = size(0.0);
        part.kind = LetterKind::Appear(Side::Left);
        f.letters = vec![part.clone()];
        assert_eq!(f.letter(0, 0.0, false).offset, [-640.0, 0.0]);
        assert_eq!(f.letter(0, 0.5, false).offset, [-320.0, 0.0]);
        assert_eq!(f.letter(0, 2.0, false).offset, [0.0, 0.0]);
        part.kind = LetterKind::Appear(Side::Random);
        f.letters = vec![part];
        for i in 0..32 {
            let [x, y] = f.letter(i, 0.0, false).offset;
            assert!(x.abs() <= 640.0 && y.abs() <= 480.0);
            assert!(x.abs() == 640.0 || y.abs() == 480.0, "a canvas away");
        }
        assert_ne!(f.letter(0, 0.0, false), f.letter(1, 0.0, false));
    }

    /// T10-219.
    #[test]
    fn a_letter_turns_between_its_two_angles_by_the_power() {
        let mut f = fx(Vec::new());
        let mut part = size(0.0);
        part.kind = LetterKind::Turn([0.0, 360.0]);
        f.letters = vec![part.clone(), part];
        assert_eq!(f.letter(0, 0.0, false).turn, 0.0);
        // Half way, and two effects add up.
        let turn = f.letter(0, 0.5, false).turn;
        assert!((turn - std::f32::consts::TAU).abs() < 1e-5, "{turn}");
        assert_eq!(f.letter(0, 0.5, false).scale, [1.0, 1.0]);
    }

    #[test]
    fn the_whole_line_graph_scales_the_power() {
        let mut part = fade();
        part.curves[3] = Curve::constant(0.5);
        let f = fx(vec![part]);
        assert!((f.at(2.0, false).unwrap().color[3] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_repeating_line_stays_in_its_held_state() {
        let f = fx(vec![fade()]);
        // Far past the end, held: still drawn, fully there.
        let s = f.at(50.0, true).unwrap();
        assert_eq!(s.color[3], 1.0);
        assert!(f.at(50.0, false).is_none());
    }

    #[test]
    fn a_linear_curve_holds_its_ends_and_is_straight_between() {
        let c = Curve {
            kind: CurveKind::Linear,
            points: vec![(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)],
            x_stretch: 1.0,
            y_stretch: 1.0,
        };
        assert_eq!(c.sample(-1.0), 0.0);
        assert!((c.sample(0.25) - 0.5).abs() < 1e-6);
        assert!((c.sample(0.75) - 0.5).abs() < 1e-6);
        assert_eq!(c.sample(2.0), 0.0);
    }
}
