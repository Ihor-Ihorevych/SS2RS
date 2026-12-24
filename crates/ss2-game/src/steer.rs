//! The puppet's feelers and its de-blocking (roadmap T09-130): what a walking puppet does when
//! something it cannot see on the navigation mesh is in its way.
//!
//! **What the original does** (`CPuppetEntity::ProcessFeelers` and `CheckEngageFeelers`, read in the
//! decompiled game code; `docs/re/puppet-entity-classes.md` lists the members). A puppet keeps one
//! steering state (`en_iFeelerSteer`): 0 straight on, 1 or -1 steering round an obstacle, 2
//! de-blocking. Two switches of the record turn the two behaviours off, `en_bDisableFeelers` and
//! `en_bDisableDeblocking` (the engine also has a global switch for each, both on by default).
//! Its crowd push (`DoFlocking`) is off by default, so there is none here: see section 5.2 of the
//! same page.
//!
//! - **De-blocking.** While the puppet wants to move, the check compares how far it is from a
//!   reference position with a quarter of what it covers in a second from a standing start (its
//!   acceleration included). Farther, the reference is moved to where it is and the timer starts
//!   again from a random share of 0.2 s; not farther, the timer counts, and when it passes 1.0 s
//!   the puppet goes into state 2: it **walks in a randomly chosen direction for 1 to 2 s**, the
//!   speed unchanged, then state 0 again. What holds it does not matter: a wall, a prop or the
//!   back of another puppet.
//! - **Feelers.** A puppet that **touched something solid or a prop** (never another puppet, never a
//!   floor it could jump onto) steers round it. It remembers the way to the contact and its distance
//!   `r`, and the side: the one that the way it wanted to go already leans to. From then on it casts
//!   a ray `2 r` long along the remembered way, a little under the contact's height (and, when the
//!   contact is high enough over the floor, a second one half `r` thick if the first meets
//!   nothing), and walks **at right angles** to it: along the wall, up to 22.5 degrees further away
//!   when the thing is nearer than `r` and as much back to it when it is farther. When the rays meet
//!   nothing it walks at 30 degrees to the remembered way and turns that way back at 180 degrees a
//!   second, so it follows a corner. It goes straight on again when the rays are clear and it has
//!   gained more than half of `r` along the way it wants, when the remembered way is turned back to
//!   where it started, or when the wall leads within 54 degrees of the way it wants.
//! - A mover may refuse the feelers: `CMCCircleAroundFoe` turns its circle round instead
//!   (`OnWallHit`).
//!
//! The numbers were read in the game module's data (T09-136). Different here: the touch is the one the
//! swept hull reports ([`crate::ground::Ground::last_touch`]) and not every contact of the step, and
//! the rays meet what the hull meets. A puppet that is told to stand keeps its timer, as in the
//! original.
//!
//! Sim-safe: the random draws come from a generator seeded by the puppet's own id.

use ss2_core::math::Vec3;

/// A puppet that wants to move slower than this, metres per second, is not trying to go anywhere.
pub const MIN_WANTED_SPEED: f32 = 0.05;
/// De-blocking: the time a puppet may go without enough progress, seconds.
pub const BLOCKED_SECONDS: f32 = 1.0;
/// De-blocking: the share of the way from a standing start in a second that counts as progress.
pub const PROGRESS_SHARE: f32 = 0.25;
/// De-blocking: the new heading is a random turn from the wanted one, between this far to the
/// left (counter-clockwise from above), radians, and [`DEBLOCK_RIGHT`] to the right: the
/// original's own, lopsided range.
pub const DEBLOCK_LEFT: f32 = 1.119;
/// De-blocking: the widest turn to the right of the wanted heading, radians.
pub const DEBLOCK_RIGHT: f32 = 2.593;
/// De-blocking: after progress the timer restarts at a random share of this, seconds.
pub const DEBLOCK_REARM: f32 = 0.2;
/// De-blocking: a puppet that wants no more than this is not blocked, metres per second.
const SLOW: f32 = 0.1;
/// Feelers: a contact nearer than this to the puppet's axis has no direction, metres.
const NEAREST_TOUCH: f32 = 0.01;
/// Feelers: the ray goes this far under the contact, metres.
const RAY_DROP: f32 = 0.1;
/// Feelers: how fast the remembered way turns back when the rays are clear, radians per second.
const TURN_BACK: f32 = std::f32::consts::PI;
/// Feelers: how far the walk leans to or from the wall per `r` it is too far or too near, radians.
const LEAN: f32 = std::f32::consts::FRAC_PI_8;
/// Feelers: how far the walk leans to where the wall was when the rays are clear, radians.
const LEAN_CLEAR: f32 = std::f32::consts::FRAC_PI_3;
/// Feelers: a wall that leads this near to the wanted way is no obstacle any more, radians.
const ALONG: f32 = 0.942_477_8;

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
    /// Feeling: the heading of the thing that was touched; de-blocking: the heading walked; radians.
    angle: f32,
    /// Feeling: that heading when the feelers engaged.
    first_angle: f32,
    /// Feeling: where the puppet was then.
    engaged_at: Vec3,
    /// Feeling: how high over the feet the contact was, and how far from them, metres.
    touched: [f32; 2],
    /// De-blocking: the position the progress is measured from.
    reference: Option<Vec3>,
    /// De-blocking: seconds without enough progress; while de-blocking, seconds left.
    timer: f32,
    /// The generator's state.
    random: u32,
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
            first_angle: 0.0,
            engaged_at: Vec3::ZERO,
            touched: [0.0; 2],
            reference: None,
            timer: 0.0,
            random: ((mixed >> 32) as u32) | 1,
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

    /// The move to try this tick instead of the mover's own ([`Walk::wanted`]). `probe` says how
    /// far along a [`Probe`] the first solid thing is.
    pub fn adjust(
        &mut self,
        switches: Switches,
        walk: &Walk,
        probe: &mut dyn FnMut(Probe) -> Option<f32>,
    ) -> Vec3 {
        let wanted = flat(walk.wanted);
        let length = wanted.length();
        let dt = walk.dt;
        if dt.is_nan() || dt <= 0.0 || length / dt < MIN_WANTED_SPEED {
            // T09-855: while de-blocking the timer is the time left of it, not the time held.
            if self.mode == Mode::Deblocking {
                self.timer = 0.0;
            }
            self.mode = Mode::Straight;
            return wanted;
        }
        let on = match self.mode {
            Mode::Straight => true,
            Mode::Feeling(_) => switches.feelers,
            Mode::Deblocking => switches.deblocking,
        };
        if !on {
            self.mode = Mode::Straight;
        }
        if self.mode == Mode::Deblocking {
            self.timer -= dt;
            if self.timer < 0.0 {
                self.mode = Mode::Straight;
                self.timer = 0.0;
            }
        } else if switches.deblocking && self.is_blocked(walk, length / dt) {
            let turn = DEBLOCK_LEFT - self.draw() * (DEBLOCK_LEFT + DEBLOCK_RIGHT);
            self.angle = heading(wanted) + turn;
            self.timer = 1.0 + self.draw();
            self.mode = Mode::Deblocking;
            self.deblocked += 1;
        } else if switches.feelers {
            self.engage(walk, wanted);
        }
        match self.mode {
            Mode::Straight => wanted,
            Mode::Deblocking => along(self.angle) * length,
            Mode::Feeling(side) => self.feel(walk, wanted, f32::from(side), probe),
        }
    }

    /// The de-blocking's progress check: whether the puppet has been held for long enough.
    fn is_blocked(&mut self, walk: &Walk, speed: f32) -> bool {
        // The time to get up to the speed, at most the second that is looked at.
        let ramp = if walk.acceleration > 0.0 {
            (speed / walk.acceleration).min(1.0)
        } else {
            0.0
        };
        let in_a_second = (1.0 - ramp) * speed + 0.5 * ramp * speed.min(walk.acceleration);
        let gone = self
            .reference
            .map_or(f32::INFINITY, |r| r.distance(walk.at));
        if speed <= SLOW || gone > PROGRESS_SHARE * in_a_second {
            self.reference = Some(walk.at);
            self.timer = self.draw() * DEBLOCK_REARM;
            return false;
        }
        self.timer += walk.dt;
        self.timer > BLOCKED_SECONDS
    }

    /// Take note of what the puppet touched in its last step, and start to steer round it.
    fn engage(&mut self, walk: &Walk, wanted: Vec3) {
        let Some(touch) = walk.touch else {
            return;
        };
        if !walk.turns_aside {
            self.mode = Mode::Straight;
            return;
        }
        let to = touch - walk.at;
        let reach = flat(to).length();
        if !(to.is_finite() && reach >= NEAREST_TOUCH) {
            return;
        }
        self.touched = [to.y, reach];
        self.angle = heading(to);
        if self.mode == Mode::Straight {
            self.first_angle = self.angle;
            self.engaged_at = walk.at;
            let side = if to.z * wanted.x - wanted.z * to.x < 0.0 {
                -1
            } else {
                1
            };
            self.mode = Mode::Feeling(side);
            self.steered += 1;
        }
    }

    /// The feelers: the move along what is in the way, to its `side` (1 left, -1 right).
    fn feel(
        &mut self,
        walk: &Walk,
        wanted: Vec3,
        side: f32,
        probe: &mut dyn FnMut(Probe) -> Option<f32>,
    ) -> Vec3 {
        let [height, reach] = self.touched;
        let ray = Probe {
            height: (height - RAY_DROP).max(0.0),
            direction: along(self.angle),
            reach: 2.0 * reach,
            radius: 0.0,
        };
        let mut hit = probe(ray);
        if hit.is_none() && 0.6 * reach + RAY_DROP < height {
            hit = probe(Probe {
                radius: 0.5 * reach,
                ..ray
            });
        }
        let length = wanted.length();
        let gained = flat(walk.at - self.engaged_at).dot(wanted / length);
        let passed = gained > 0.5 * reach;
        let lean = if let Some(distance) = hit {
            (1.0 - distance / reach) * LEAN
        } else {
            let before = wrapped(self.angle - self.first_angle);
            self.angle = wrapped(self.angle - side * TURN_BACK * walk.dt);
            let after = wrapped(self.angle - self.first_angle);
            if passed || before != 0.0 && before * after <= 0.0 {
                self.mode = Mode::Straight;
                return wanted;
            }
            -LEAN_CLEAR
        };
        let way = self.angle + side * (std::f32::consts::FRAC_PI_2 + lean);
        if passed && wrapped(heading(wanted) - way).abs() <= ALONG {
            self.mode = Mode::Straight;
            return wanted;
        }
        along(way) * length
    }
}

/// What a puppet's step wants and met ([`Steering::adjust`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walk {
    /// Where its feet are.
    pub at: Vec3,
    /// The horizontal step its mover wants.
    pub wanted: Vec3,
    /// This tick's length, seconds.
    pub dt: f32,
    /// How fast it gets up to its speed, metres per second squared; 0 when unknown (at once).
    pub acceleration: f32,
    /// Where it touched something solid or a prop in its last step.
    pub touch: Option<Vec3>,
    /// Its mover lets it steer round that (`OnWallHit`).
    pub turns_aside: bool,
}

/// A feeler: a ray from the puppet's axis, or a ball sent along it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Probe {
    /// How high over the feet it starts, metres.
    pub height: f32,
    /// The horizontal unit way it goes.
    pub direction: Vec3,
    /// How far, metres.
    pub reach: f32,
    /// The ball's radius, metres; 0 for a ray.
    pub radius: f32,
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// The heading of `v`: 0 along -z, positive counter-clockwise seen from above.
fn heading(v: Vec3) -> f32 {
    (-v.x).atan2(-v.z)
}

/// The unit vector of a heading.
fn along(heading: f32) -> Vec3 {
    let (s, c) = heading.sin_cos();
    Vec3::new(-s, 0.0, -c)
}

/// `angle` as one from -pi up to pi.
fn wrapped(angle: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    (angle + PI).rem_euclid(TAU) - PI
}

#[cfg(test)]
#[path = "steer_tests.rs"]
mod tests;
