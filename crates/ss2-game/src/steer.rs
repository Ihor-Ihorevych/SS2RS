//! The puppet's feelers and its de-blocking (roadmap T09-130): what a walking puppet does when
//! something it cannot see on the navigation mesh is in its way.
//!
//! **What the original does** (`CPuppetEntity::ProcessFeelers` and `CheckEngageFeelers`, read in the
//! decompiled game code; `docs/re/puppet-entity-classes.md` lists the members). A puppet keeps one
//! steering state (`en_iFeelerSteer`): 0 straight on, 1 or -1 steering round an obstacle, 2
//! de-blocking. Two switches of the record turn the two behaviours off, `en_bDisableFeelers` and
//! `en_bDisableDeblocking` (the engine also has a global switch for each; their defaults are not in
//! the tree, so both are taken as on).
//!
//! - **De-blocking.** While the puppet wants to move (its desired velocity is not near zero) the
//!   check compares how far it is from a reference position with the distance it would cover at
//!   that speed; far enough, the reference is moved to where it is and the timer starts again from a
//!   random offset; not far enough, the timer counts the step, and when it passes 1.0 s the puppet
//!   goes into state 2: it **walks in a randomly chosen direction for a random time** (about 1 to 2
//!   s, the speed unchanged), then state 0 again.
//! - **Feelers.** A ray cast ahead of the puppet along its heading (on a ray category of its own,
//!   `local_nav_feelers`, at a height read from the goal) finds what is in the way; the puppet turns
//!   its heading away from it at a fixed rate in the direction chosen when the feelers engaged (the
//!   side of the cross product of the wanted direction and the current one), and turns back to the
//!   original heading when the ray is clear again, then state 0. The engine's help text says
//!   characters use feelers to avoid dynamic objects (`docs/re/ai.md`).
//!
//! **What this module is.** The same two behaviours as a stand-in on the swept hull
//! ([`crate::hull`]): the steering state and its switches are the original's; the numbers the
//! decompiled code does not give are labelled.
//!
//! **Stand-ins, labelled.**
//!
//! - The de-blocking's check interval ([`CHECK_SECONDS`]) and the share of the expected distance that
//!   counts as progress ([`PROGRESS_SHARE`]). The turn ([`DEBLOCK_LEFT`], [`DEBLOCK_RIGHT`]),
//!   the random time on the new heading (1 to 2 s) and [`DEBLOCK_REARM`] are the original's.
//! - The feelers engage when the last move met a wall or a body (the original engages them on its
//!   own test of the goal), probe [`FEELER_REACH`] metres ahead with the hull's own sweep (not a
//!   ray), choose the side the wall's tangent leads to, and turn at [`TURN_RATE`].
//!
//! Sim-safe: the random draws come from a generator seeded by the puppet's own id.

use ss2_core::math::Vec3;

/// A puppet that wants to move slower than this, metres per second, is not trying to go anywhere.
pub const MIN_WANTED_SPEED: f32 = 0.05;
/// De-blocking: the time a puppet may go without enough progress, seconds (read).
pub const BLOCKED_SECONDS: f32 = 1.0;
/// De-blocking: the time over which the progress is measured, seconds (**stand-in**).
pub const CHECK_SECONDS: f32 = 1.0;
/// De-blocking: the share of the distance the wanted speed covers in [`CHECK_SECONDS`] that counts as
/// progress (**stand-in**).
pub const PROGRESS_SHARE: f32 = 0.25;
/// De-blocking: the new heading is a random turn from the wanted one, between this far to the
/// left (counter-clockwise from above), radians, and [`DEBLOCK_RIGHT`] to the right: the
/// original's own, lopsided range.
pub const DEBLOCK_LEFT: f32 = 1.119;
/// De-blocking: the widest turn to the right of the wanted heading, radians.
pub const DEBLOCK_RIGHT: f32 = 2.593;
/// De-blocking: after progress the timer restarts at a random share of this, seconds.
pub const DEBLOCK_REARM: f32 = 0.2;
/// Feelers: how far ahead they look beyond the hull, metres (**stand-in**).
pub const FEELER_REACH: f32 = 1.5;
/// Feelers: the turn away from an obstacle, radians per second (**stand-in**).
pub const TURN_RATE: f32 = 3.0;
/// Feelers: the widest turn away from the wanted heading, radians (**stand-in**).
pub const MAX_TURN: f32 = 1.6;

/// A puppet stands when, over [`PROGRESS_WINDOW`], it gains under this share of what it asked for (**stand-in**, T09-732).
pub const STANDS_BELOW: f32 = 0.25;
/// The time over which a puppet's way gained is compared with what it asked for, seconds (**stand-in**, T09-732).
pub const PROGRESS_WINDOW: f32 = 0.3;
/// A standing puppet moves again when it gains this share of what it asked for (**stand-in**, T09-732).
pub const MOVES_AGAIN: f32 = 0.5;

/// The two record switches (`en_bDisableFeelers`, `en_bDisableDeblocking`), as "enabled".
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Switches {
    /// The feelers are on.
    pub feelers: bool,
    /// The de-blocking is on.
    pub deblocking: bool,
}

impl Default for Switches {
    fn default() -> Self {
        Self {
            feelers: true,
            deblocking: true,
        }
    }
}

/// What a puppet's steering is doing (`en_iFeelerSteer`).
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Mode {
    /// Straight on (0).
    #[default]
    Straight,
    /// Steering round something, to the side `1` or `-1`.
    Feeling(i8),
    /// De-blocking (2).
    Deblocking,
}

/// A puppet's steering state.
#[derive(Default, Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Steering {
    mode: Mode,
    /// The turn away from the wanted heading while feeling, radians (positive: counter-clockwise seen from above).
    angle: f32,
    /// De-blocking: the position the progress is measured from.
    reference: Option<Vec3>,
    /// De-blocking: seconds without enough progress; while de-blocking, seconds left.
    timer: f32,
    /// De-blocking: the heading walked, radians.
    heading: f32,
    /// The generator's state.
    random: u32,
    /// The last move was held.
    held: bool,
    /// Where the progress window began, and how long ago, seconds (T09-732).
    anchor: Option<(Vec3, f32)>,
    /// What it asked for since, metres.
    asked: f32,
    /// It is standing in the queue now ([`Steering::note_progress`]).
    standing: bool,
    /// How often each behaviour engaged (diagnostics).
    deblocked: u32,
    steered: u32,
}

impl Steering {
    /// The state of a puppet whose own id is `key`.
    #[must_use]
    pub fn for_key(key: u64) -> Self {
        let mixed = key.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        Self {
            mode: Mode::Straight,
            angle: 0.0,
            reference: None,
            timer: 0.0,
            heading: 0.0,
            random: ((mixed >> 32) as u32) | 1,
            held: false,
            anchor: None,
            asked: 0.0,
            standing: false,
            deblocked: 0,
            steered: 0,
        }
    }

    /// What it is doing.
    #[must_use]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// How many times the de-blocking engaged.
    #[must_use]
    pub fn deblock_count(&self) -> u32 {
        self.deblocked
    }

    /// How many times the feelers engaged.
    #[must_use]
    pub fn feeler_count(&self) -> u32 {
        self.steered
    }

    fn draw(&mut self) -> f32 {
        let mut x = self.random;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.random = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }

    /// Note how the last move came out: `held` when a wall, a body or a field cut it to less than
    /// half of what was wanted (the de-blocking only counts time the puppet was held, not time it
    /// spent turning or waiting).
    pub fn note_move(&mut self, held: bool) {
        self.held = held;
    }

    /// Note, for the animation (T09-732), where the puppet stands after a move for which it asked `want`
    /// metres (horizontal). Every [`PROGRESS_WINDOW`] seconds the distance it got from where it was is
    /// compared with what it asked for over that time: under [`STANDS_BELOW`] of it and it stands in the
    /// queue ([`Self::stands`]) until it gets [`MOVES_AGAIN`] of it, so that a character wedged in a crowd, or
    /// shaking against a body, does not run on the spot while it makes no way.
    pub fn note_progress(&mut self, at: Vec3, want: f32, dt: f32) {
        if want <= 1e-4 {
            self.anchor = None;
            self.asked = 0.0;
            self.standing = false;
            return;
        }
        let (from, since) = self.anchor.get_or_insert((at, 0.0));
        *since += dt.max(0.0);
        self.asked += want;
        if *since < PROGRESS_WINDOW {
            return;
        }
        let got = Vec3::new(at.x - from.x, 0.0, at.z - from.z).length();
        let share = got / self.asked.max(1e-4);
        if share < STANDS_BELOW {
            self.standing = true;
        } else if share >= MOVES_AGAIN {
            self.standing = false;
        }
        self.anchor = Some((at, 0.0));
        self.asked = 0.0;
    }

    /// Whether the puppet is held in a crowd or against a wall and should stand instead of running
    /// ([`Self::note_progress`]).
    #[must_use]
    pub fn stands(&self) -> bool {
        self.standing
    }

    /// The move to try this tick instead of `wanted` (the horizontal step of the mover) for a puppet
    /// at `at`. `blocked` says whether the last move met a wall, with its horizontal normal;
    /// `clear(direction, reach)` whether the hull can go `reach` metres along the unit `direction`.
    pub fn adjust(
        &mut self,
        switches: Switches,
        at: Vec3,
        wanted: Vec3,
        dt: f32,
        blocked: Option<Vec3>,
        clear: &mut dyn FnMut(Vec3, f32) -> bool,
    ) -> Vec3 {
        let wanted = Vec3::new(wanted.x, 0.0, wanted.z);
        let length = wanted.length();
        if dt.is_nan() || dt <= 0.0 || length / dt < MIN_WANTED_SPEED {
            self.mode = Mode::Straight;
            self.angle = 0.0;
            self.reference = None;
            self.timer = 0.0;
            return wanted;
        }
        let speed = length / dt;
        if matches!(self.mode, Mode::Deblocking) && !switches.deblocking {
            self.mode = Mode::Straight;
        }
        if matches!(self.mode, Mode::Feeling(_)) && !switches.feelers {
            self.mode = Mode::Straight;
            self.angle = 0.0;
        }
        if self.mode == Mode::Deblocking {
            self.timer -= dt;
            if self.timer > 0.0 {
                return Vec3::new(-self.heading.sin(), 0.0, -self.heading.cos()) * length;
            }
            self.mode = Mode::Straight;
            self.reference = Some(at);
            self.timer = 0.0;
        }
        if switches.deblocking && self.deblock_check(at, speed, wanted, dt) {
            return Vec3::new(-self.heading.sin(), 0.0, -self.heading.cos()) * length;
        }
        if switches.feelers {
            return self.feel(wanted, dt, blocked, clear);
        }
        wanted
    }

    /// The de-blocking's progress check; `true` when it engaged this tick.
    fn deblock_check(&mut self, at: Vec3, speed: f32, wanted: Vec3, dt: f32) -> bool {
        let Some(reference) = self.reference else {
            self.reference = Some(at);
            self.timer = self.draw() * DEBLOCK_REARM;
            return false;
        };
        let moved = Vec3::new(at.x - reference.x, 0.0, at.z - reference.z).length();
        if moved >= PROGRESS_SHARE * speed * CHECK_SECONDS {
            self.reference = Some(at);
            self.timer = self.draw() * DEBLOCK_REARM;
            return false;
        }
        if !self.held {
            return false;
        }
        self.timer += dt;
        if self.timer <= BLOCKED_SECONDS {
            return false;
        }
        // Held for a second: a direction within a quarter turn of the wanted one, for one to two
        // seconds.
        let ahead = (-wanted.x).atan2(-wanted.z);
        let turn = DEBLOCK_LEFT - self.draw() * (DEBLOCK_LEFT + DEBLOCK_RIGHT);
        self.heading = ahead + turn;
        self.timer = 1.0 + self.draw();
        self.mode = Mode::Deblocking;
        self.deblocked += 1;
        true
    }

    /// The feelers: the move turned away from what is in the way.
    fn feel(
        &mut self,
        wanted: Vec3,
        dt: f32,
        blocked: Option<Vec3>,
        clear: &mut dyn FnMut(Vec3, f32) -> bool,
    ) -> Vec3 {
        let length = wanted.length();
        let direction = wanted / length;
        let reach = FEELER_REACH + length;
        match self.mode {
            Mode::Straight => {
                let Some(normal) = blocked else {
                    return wanted;
                };
                // Engage: to the side the wall's tangent leads to along the wanted way.
                let tangent = Vec3::new(-normal.z, 0.0, normal.x);
                let mut side = if tangent.dot(direction) >= 0.0 { 1 } else { -1 };
                let left = rotate(direction, 0.7);
                let right = rotate(direction, -0.7);
                match (clear(left, reach), clear(right, reach)) {
                    (true, false) => side = 1,
                    (false, true) => side = -1,
                    _ => {}
                }
                self.mode = Mode::Feeling(side);
                self.angle = 0.0;
                self.steered += 1;
                self.turn(wanted, dt, side, true)
            }
            Mode::Feeling(side) => {
                let straight_clear = clear(direction, reach);
                self.turn(wanted, dt, side, !straight_clear)
            }
            Mode::Deblocking => wanted,
        }
    }

    /// Turn further from the wanted heading (`away`) or back towards it, and return the move.
    fn turn(&mut self, wanted: Vec3, dt: f32, side: i8, away: bool) -> Vec3 {
        let step = TURN_RATE * dt;
        let sign = f32::from(side);
        if away {
            self.angle = (self.angle + step).min(MAX_TURN);
        } else {
            self.angle = (self.angle - step).max(0.0);
            if self.angle <= 0.0 {
                self.mode = Mode::Straight;
                return wanted;
            }
        }
        rotate(wanted, self.angle * sign)
    }
}

/// `v` turned by `angle` radians about the vertical axis (positive: counter-clockwise seen from above).
fn rotate(v: Vec3, angle: f32) -> Vec3 {
    let (s, c) = angle.sin_cos();
    Vec3::new(v.x * c - v.z * s, v.y, v.x * s + v.z * c)
}

#[cfg(test)]
#[path = "steer_tests.rs"]
mod tests;
