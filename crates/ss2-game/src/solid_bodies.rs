//! The characters as obstacles of the walking player (roadmap T09-205): what stops him, what
//! gives way, and why he can never be held for good.
//!
//! **What the original does** (`docs/re/wld-physics.md`, the table of hull categories): the hulls
//! of every character (`character`) and the player's (`player`) collide with each other, whatever
//! the size, the alignment (enemies, bystanders and animals alike) or the way it moves; the body
//! of a dead one becomes `corpse`, which both pass through. Both are rigid bodies with a mass
//! (the mechanism template's: the player 100, a chicken 10, a Kleer 70, an albino 850) driven by
//! a motion joint whose force is the mass times the record's acceleration (the player's 75), so
//! the player shoves a light character aside and is stopped by a heavy one. A character's hull is
//! not ground: only `solid` and `prop` are (the legged puppet's touch handler, read in the
//! decompiled game code), so nobody jumps off another's head.
//!
//! **What this module is.** The walker meets the level only; the characters are a rule on its
//! velocity, applied before each step, so the walker's own collision still keeps it out of the
//! walls whatever the bodies do to it:
//!
//! - it may not move **further into** a body (it slides along it), and may always move away;
//! - a body it is deep in (a spawn, a leap, a boss that walks anywhere) pushes it out;
//! - falling onto a head it slides off;
//! - a light walking character is shoved aside ([`push_share`]).
//!
//! **Stand-ins, labelled.** The mass ratio of [`push_share`] for the solver; no character shoves
//! the player (puppets stop at him, [`crate::hull::Crowd`]); the hulls stand at their rest
//! placement ([`crate::puppet_body`]); a dead or knocked-down character is passed through at
//! once (the original: from its ragdoll's start, and a living ragdoll stays solid); parts wider
//! than [`WIDEST_PART`] are left out (the decks of the pyramid boss, which are floors in all but
//! name). The original's rigid bodies can wedge a player; here [`Grip`] lets him through
//! when nothing else would.
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use std::collections::BTreeMap;

use ss2_core::math::{Vec2, Vec3};

use crate::hull::player_spacing;
use crate::player_hull::PLAYER_HULL_RADIUS;

/// The player's mass (the template `Default` of his mechanism).
pub const PLAYER_MASS: f32 = 100.0;
/// The force that drives the player: his mass times `pep_fAcceleration` of 75.
pub const PLAYER_DRIVE: f32 = PLAYER_MASS * 75.0;
/// From this mass up a body is not squeezed past (**stand-in**): the bosses and the big tanks.
pub const HEAVY_MASS: f32 = 1000.0;
/// A part wider than this from its axis is not an obstacle (**stand-in**), metres.
pub const WIDEST_PART: f32 = 15.0;
/// The speed a body the player is in pushes him out with (**stand-in**), metres per second.
const PUSH_OUT_SPEED: f32 = 4.0;
/// The speed he slides off a head with (**stand-in**), metres per second.
const SLIDE_OFF_SPEED: f32 = 6.0;
/// A head sunk into less than this is only stood on, metres.
const TOUCH: f32 = 0.05;
/// A body the player is in by less than this does not push him, it only stops him going on
/// (a shield held in front of its owner, a puppet that came close), metres.
const DEEP: f32 = 0.25;
/// A body within this of the player can be what holds him, metres.
const HOLDING: f32 = 0.15;
/// The most a character is shoved in one step, metres.
const MOST_SHOVE: f32 = 0.2;
/// How long the player pushes at a body with nowhere to go before it lets him through, seconds.
const ENCLOSED_AFTER: f32 = 0.3;
/// How long he pushes at one that is not heavy before it lets him through, seconds: a character
/// jammed in a doorway.
const SQUEEZE_AFTER: f32 = 1.5;
/// A body that let him through stays open at least this long, seconds.
const OPEN_AT_LEAST: f32 = 0.5;
/// Getting this far from where he stands counts as a way out, metres.
const WAY_OUT: f32 = 1.5;

/// One hull of a character: a rounded upright shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    /// Its centre.
    pub centre: Vec3,
    /// The half extents of its core along x and z: zero for a round one.
    pub half: Vec2,
    /// The rounding round the core.
    pub radius: f32,
    /// Half the height of the core.
    pub half_height: f32,
}

/// Where the player is against one part.
#[derive(Clone, Copy, Debug)]
struct Meet {
    /// How far he may still come, metres; below zero he is in it.
    gap: f32,
    /// The horizontal unit vector from the part to him.
    out: Vec3,
    /// Whether he is over it.
    above: bool,
}

impl Part {
    /// Where the player's capsule on `feet`, `height` tall, is against this part; `None` when it
    /// passes over or under it. `way` is the way out for a player on its very axis.
    fn meet(&self, feet: Vec3, height: f32, way: Vec3) -> Option<Meet> {
        let low = feet.y + PLAYER_HULL_RADIUS;
        let high = feet.y + (height - PLAYER_HULL_RADIUS).max(PLAYER_HULL_RADIUS);
        let (bottom, top) = (
            self.centre.y - self.half_height,
            self.centre.y + self.half_height,
        );
        let above = low > top;
        let apart = if above {
            low - top
        } else {
            (bottom - high).max(0.0)
        };
        let spacing = player_spacing(self.radius + PLAYER_HULL_RADIUS);
        if apart >= spacing {
            return None;
        }
        let keep = (spacing * spacing - apart * apart).sqrt();
        let (dx, dz) = (feet.x - self.centre.x, feet.z - self.centre.z);
        let (ex, ez) = (dx.abs() - self.half.x, dz.abs() - self.half.y);
        let (distance, out) = if ex > 0.0 || ez > 0.0 || self.half == Vec2::ZERO {
            let v = Vec3::new(ex.max(0.0).copysign(dx), 0.0, ez.max(0.0).copysign(dz));
            let distance = v.length();
            (distance, if distance > 1e-4 { v / distance } else { way })
        } else if ex > ez {
            (ex, Vec3::X * 1f32.copysign(dx))
        } else {
            (ez, Vec3::Z * 1f32.copysign(dz))
        };
        Some(Meet {
            gap: distance - keep,
            out,
            above,
        })
    }
}

/// Where a player is against the nearest hull of a body ([`Solid::contact`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// How far he may still come, metres; below zero he is in it.
    pub gap: f32,
    /// The horizontal unit vector from the body to him.
    pub out: Vec3,
    /// Whether he is over it.
    pub above: bool,
}

/// A character in the player's way.
#[derive(Clone, Debug, PartialEq)]
pub struct Solid {
    /// The puppet's id.
    pub id: u64,
    /// Its hulls.
    pub parts: Vec<Part>,
    /// How much of the player's way into it it gives up ([`push_share`]).
    pub share: f32,
    /// Whether it is too heavy to squeeze past.
    pub heavy: bool,
}

impl Solid {
    /// The way out of the very axis of this body: a fixed one from its id.
    fn way(&self) -> Vec3 {
        let angle = (self.id.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as f32
            / (1u64 << 24) as f32
            * std::f32::consts::TAU;
        Vec3::new(angle.cos(), 0.0, angle.sin())
    }

    fn meets(&self, feet: Vec3, height: f32) -> impl Iterator<Item = Meet> + '_ {
        let way = self.way();
        self.parts
            .iter()
            .filter_map(move |p| p.meet(feet, height, way))
    }

    /// The part he is furthest into, or nearest to.
    fn nearest(&self, feet: Vec3, height: f32) -> Option<Meet> {
        self.meets(feet, height)
            .min_by(|a, b| a.gap.total_cmp(&b.gap))
    }

    /// How far a player on `feet`, `height` tall, is from this body, and which way from it: its
    /// nearest hull. `None` when he passes over or under all of them.
    #[must_use]
    pub fn contact(&self, feet: Vec3, height: f32) -> Option<Contact> {
        self.nearest(feet, height).map(|m| Contact {
            gap: m.gap,
            out: m.out,
            above: m.above,
        })
    }

    /// Move it by `by`.
    pub fn shift(&mut self, by: Vec3) {
        for part in &mut self.parts {
            part.centre += by;
        }
    }
}

/// How much of the player's way into a walking character of mass `mass`, that brakes with
/// `deceleration`, it gives up: none when it holds against his drive, else the share a contact of
/// the two masses would give it.
#[must_use]
pub fn push_share(mass: f32, deceleration: f32) -> f32 {
    if !mass.is_finite() || mass <= 0.0 || mass * deceleration >= PLAYER_DRIVE {
        return 0.0;
    }
    PLAYER_MASS / (PLAYER_MASS + mass)
}

/// `velocity`'s horizontal part for a player at `feet`, without what would take him further into
/// a body of `solids` within `dt` seconds. Away from a body and along it is never held back; with
/// bodies on all the sides he asks for, nothing is left.
#[must_use]
pub fn limit(velocity: Vec3, feet: Vec3, height: f32, solids: &[Solid], dt: f32) -> Vec3 {
    let mut v = Vec3::new(velocity.x, 0.0, velocity.z);
    if dt <= 0.0 {
        return v;
    }
    for _ in 0..6 {
        let mut held = false;
        for meet in solids.iter().flat_map(|s| s.meets(feet, height)) {
            let over = -v.dot(meet.out) - meet.gap.max(0.0) / dt;
            if over > 1e-3 {
                v += meet.out * over;
                held = true;
            }
        }
        if !held {
            return v;
        }
    }
    Vec3::ZERO
}

/// How a player who is in a body, or on one, is moved out of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PushOut {
    /// The horizontal velocity he is to have at least along this.
    pub velocity: Vec3,
    /// Whether he is over a head, which holds him up while he slides off it.
    pub held_up: bool,
}

/// The way out of the bodies a player at `feet` is in; `airborne` when he is not on a floor.
#[must_use]
pub fn push_out(feet: Vec3, height: f32, solids: &[Solid], airborne: bool) -> PushOut {
    let mut sum = Vec3::ZERO;
    let mut held_up = false;
    for solid in solids {
        if let Some(meet) = solid.nearest(feet, height) {
            let on_top = airborne && meet.above;
            if meet.gap < -(if on_top { TOUCH } else { DEEP }) {
                sum += meet.out * -meet.gap;
                held_up |= on_top;
            }
        }
    }
    let speed = if held_up {
        SLIDE_OFF_SPEED
    } else {
        PUSH_OUT_SPEED
    };
    PushOut {
        velocity: sum.try_normalize().map_or(Vec3::ZERO, |d| d * speed),
        held_up,
    }
}

/// The characters the player's wished velocity `wish` shoves in `dt` seconds, and how far.
#[must_use]
pub fn shoves(wish: Vec3, feet: Vec3, height: f32, solids: &[Solid], dt: f32) -> Vec<(u64, Vec3)> {
    let wish = Vec3::new(wish.x, 0.0, wish.z);
    solids
        .iter()
        .filter(|s| s.share > 0.0)
        .filter_map(|solid| {
            let meet = solid.nearest(feet, height)?;
            let into = -wish.dot(meet.out) * dt;
            let deeper = into - meet.gap;
            (into > 0.0 && deeper > 0.0)
                .then(|| (solid.id, -meet.out * (deeper * solid.share).min(MOST_SHOVE)))
        })
        .collect()
}

/// Whether there is a way out of where the player stands: a heading that gets him 1.5 m
/// away, sliding along the bodies. `clear` says whether the level lets him from one point to the
/// next.
#[must_use]
pub fn way_out(
    feet: Vec3,
    height: f32,
    solids: &[Solid],
    clear: &dyn Fn(Vec3, Vec3) -> bool,
) -> bool {
    const HEADINGS: u16 = 16;
    const STEP: f32 = 0.1;
    (0..HEADINGS).any(|i| {
        let angle = f32::from(i) / f32::from(HEADINGS) * std::f32::consts::TAU;
        let wanted = Vec3::new(angle.cos(), 0.0, angle.sin());
        let mut at = feet;
        for _ in 0..25 {
            let step = limit(wanted, at, height, solids, STEP) * STEP;
            if step.length() < STEP * 0.1 || !clear(at, at + step) {
                return false;
            }
            at += step;
            if (at - feet).length() >= WAY_OUT {
                return true;
            }
        }
        false
    })
}

/// What holds the player among the bodies, and which of them have let him through: the promise
/// that he is never held for good. He pushes at a body and gets nowhere: with no way out at all
/// ([`way_out`]) every body round him opens after a moment, else those that are not heavy open
/// after a longer one. An open body stays so while he walks on in it; once he is clear of it,
/// or stops, it is solid again (and, deep in it, pushes him out).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Grip {
    held: f32,
    /// The open bodies and how long each stays open at least.
    open: BTreeMap<u64, f32>,
}

impl Grip {
    /// Whether body `id` lets him through.
    #[must_use]
    pub fn passes(&self, id: u64) -> bool {
        self.open.contains_key(&id)
    }

    /// Close the bodies he is clear of, `dt` seconds on; all that have been open long enough
    /// when he does not ask to go anywhere (`walking` false).
    pub fn close(&mut self, feet: Vec3, height: f32, solids: &[Solid], walking: bool, dt: f32) {
        self.open.retain(|id, least| {
            *least -= dt;
            solids.iter().find(|s| s.id == *id).is_some_and(|s| {
                *least > 0.0 || walking && s.nearest(feet, height).is_some_and(|m| m.gap < 0.0)
            })
        });
    }

    /// The bodies among `solids` that hold a player at `feet` who wants to go the way `wish`
    /// (zero: none), or that he stands on.
    #[must_use]
    pub fn holders(feet: Vec3, height: f32, wish: Vec3, solids: &[Solid]) -> Vec<&Solid> {
        let wish = wish.normalize_or_zero();
        solids
            .iter()
            .filter(|s| {
                s.meets(feet, height)
                    .any(|m| m.gap < HOLDING && (m.above || -wish.dot(m.out) > 0.3))
            })
            .collect()
    }

    /// One step of `dt` seconds. `holders` are the bodies he pushed at without getting anywhere
    /// (empty when he moved freely), `solids` all those not open, `enclosed` answers whether
    /// there is no way out.
    pub fn step(
        &mut self,
        holders: &[&Solid],
        solids: &[Solid],
        enclosed: impl FnOnce() -> bool,
        dt: f32,
    ) {
        if holders.is_empty() {
            self.held = (self.held - dt).max(0.0);
            return;
        }
        self.held += dt;
        if self.held >= ENCLOSED_AFTER && enclosed() {
            self.open
                .extend(solids.iter().map(|s| (s.id, OPEN_AT_LEAST)));
            self.held = 0.0;
        } else if self.held >= SQUEEZE_AFTER && holders.iter().any(|s| !s.heavy) {
            self.open.extend(
                holders
                    .iter()
                    .filter(|s| !s.heavy)
                    .map(|s| (s.id, OPEN_AT_LEAST)),
            );
            self.held = 0.0;
        }
    }
}

#[cfg(test)]
#[path = "solid_bodies_tests.rs"]
mod tests;
