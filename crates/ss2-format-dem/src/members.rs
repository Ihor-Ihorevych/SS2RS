//! The network descriptors of the classes after and beside the puppet prefix (spec section 6).
//!
//! A descriptor is the class's flagged members, parents first, each in its table's declared order; a
//! `Vector3f` takes three float slots and a placement (a quaternion, then a position) seven. The tables
//! are transcribed by name and kind from the class member tables and checked against the demos: every
//! create and update body of the classes below reads to its end mark, apart from the few the spec lists.

use crate::bits::Kind;
use crate::bits::Kind::{Bool as B, Float as F, Handle as H, String as S, U8, U32 as U};
use crate::classes;
use crate::puppet::PUPPET_KINDS;

/// Joins two member tables.
const fn cat<const N: usize>(a: &[Kind], b: &[Kind]) -> [Kind; N] {
    assert!(a.len() + b.len() == N);
    let mut out = [U; N];
    let mut i = 0;
    while i < N {
        out[i] = if i < a.len() { a[i] } else { b[i - a.len()] };
        i += 1;
    }
    out
}

const V3: [Kind; 3] = [F; 3];
const PLACEMENT: [Kind; 7] = [F; 7];

/// Legged characters: the puppet's members, then the pose and the emotion.
pub const LEGGED_KINDS: [Kind; 84] = cat(&PUPPET_KINDS, &[U, U]);

/// Turrets: the puppet's members, then the parent entity and the placement relative to it.
pub const TURRET_KINDS: [Kind; 90] = cat(&PUPPET_KINDS, &cat::<8>(&[H], &PLACEMENT));

/// The inventory: lives, weapons owned, weapons held in pairs, eleven ammunition counts.
const INVENTORY: [Kind; 14] = [U; 14];
/// The last selected and the to-be-raised weapons (five), then the four jump power-up numbers.
const WEAPON_STATE: [Kind; 9] = [U, U, U, U, U, F, F, F, F];
/// The last combo weapons and the dual wielding flag. The demos that ship with the game have no such
/// three members (they read only without them).
const COMBO: [Kind; 3] = [U, U, B];
/// Cheats, chapter, name, model, preferences, damage cues and the score.
const PLAYER_TAIL: [Kind; 21] = [
    U, H, S, S, B, B, B, U8, U8, B, U, U, U, U, U, B, U, F, U, B, B,
];

const PLAYER_HEAD: [Kind; 107] = cat(&cat::<98>(&LEGGED_KINDS, &INVENTORY), &WEAPON_STATE);

/// The player puppet, as recorded by the installed build.
pub const PLAYER_KINDS: [Kind; 131] = cat(&cat::<110>(&PLAYER_HEAD, &COMBO), &PLAYER_TAIL);

/// The player puppet in the demos that ship with the game (no combo weapon members).
pub const PLAYER_KINDS_SHIPPED: [Kind; 128] = cat(&PLAYER_HEAD, &PLAYER_TAIL);

/// The player brain: the puppet it drives, then the player's input and what the server knows of it.
pub const BRAIN_KINDS: [Kind; 26] = [
    H, U8, H, F, U, S, // puppet, reset look, auto aimed, hit distance, player, name
    F, F, F, // look direction: heading, pitch (positive is up), bank
    F, F, F, F, F, F, // relative movement, predicted velocity correction
    U8, F, F, F, H, H, // reset position, last server position, floor, mover
    B, U8, H, B, H, // invulnerable, fire buttons, entity in view, has one, usable entity
];

/// A player weapon: last fire power, weapon index, player, right hand.
pub const WEAPON_KINDS: [Kind; 4] = [F, U, U, B];

/// A projectile: power, stretch, owner, parameter file, damage multiplier, placement, velocity,
/// original placement.
pub const PROJECTILE_KINDS: [Kind; 22] = cat(
    &cat::<12>(&[F, F, H, U, F], &PLACEMENT),
    &cat::<10>(&V3, &PLACEMENT),
);

/// An item: visibility, original placement, spawner, no gravity, desired velocity, placement, body.
pub const ITEM_KINDS: [Kind; 21] = cat(
    &cat::<13>(&cat::<8>(&[U], &PLACEMENT), &cat::<5>(&[H, B], &V3)),
    &cat::<8>(&PLACEMENT, &[U]),
);

/// A piece of debris.
pub const DEBRIS_KINDS: [Kind; 29] = cat(
    &cat::<14>(
        &cat::<6>(&[F, F, U, U, U], &[B]),
        &cat::<8>(&cat::<6>(&V3, &V3), &[H, B]),
    ),
    &cat::<15>(&cat::<14>(&PLACEMENT, &PLACEMENT), &[U]),
);

/// A prop.
pub const PROP_KINDS: [Kind; 34] = cat(
    &cat::<13>(&[U, U, U, B, F, F], &PLACEMENT),
    &cat::<21>(
        &[U, B, F, U, F, F, U, B],
        &cat::<13>(&cat::<10>(&PLACEMENT, &V3), &[B, U, B]),
    ),
);

/// A simple effect.
pub const EFFECT_KINDS: [Kind; 26] = cat(
    &cat::<10>(&[U, U, U], &PLACEMENT),
    &cat::<16>(
        &cat::<8>(&[F, F], &cat::<6>(&V3, &V3)),
        &[F, F, F, F, F, U, U, F],
    ),
);

/// A level door (the base entity has no replicated member): locked, the animation flags, the
/// current animation (a string table index), how far into it in seconds, and the door state
/// (1 closed, 2 closing, 3 opening, 4 open).
pub const DOOR_KINDS: [Kind; 5] = [B, U, U, F, U];

/// An animated mover: the default placement, relative path, animation config, looping, the current
/// animation and how far into it in seconds.
pub const MOVER_KINDS: [Kind; 12] = cat(&PLACEMENT, &[B, U, B, U, F]);

/// A static model: the model, hidden, flags, then what a macro made its animation do, and how far
/// into the animation it is in seconds.
pub const STATIC_MODEL_KINDS: [Kind; 15] = [U, B, U, B, U, U, F, F, F, U, F, F, B, F, F];

/// What kind of thing a class code is, for the classes that are not puppets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thing {
    /// A player weapon in the hands (rocket launcher, minigun, ...).
    Weapon,
    /// A projectile in flight.
    Projectile,
    /// A pickup.
    Item,
    /// A piece of debris.
    Debris,
    /// A prop.
    Prop,
}

impl Thing {
    /// The thing a class code names.
    pub fn of(code: u32) -> Option<Thing> {
        Some(match code {
            0x17006 | 0x17008 | 0x17012 | 0x17014 | 0x17016 => Thing::Weapon,
            0x16017 => Thing::Projectile,
            0x16013 => Thing::Debris,
            0x19001 => Thing::Prop,
            _ if classes::class_name(code)
                .is_some_and(|n| n.contains("Item") && n.ends_with("Entity")) =>
            {
                Thing::Item
            }
            _ => return None,
        })
    }

    /// The member table.
    pub fn kinds(self) -> &'static [Kind] {
        match self {
            Thing::Weapon => &WEAPON_KINDS,
            Thing::Projectile => &PROJECTILE_KINDS,
            Thing::Item => &ITEM_KINDS,
            Thing::Debris => &DEBRIS_KINDS,
            Thing::Prop => &PROP_KINDS,
        }
    }

    /// Where the position (x, y, z) starts in the placement the server sends, and in the original
    /// placement, for the classes that have them.
    pub fn position_members(self) -> Option<(u8, Option<u8>)> {
        // a placement's position follows its four quaternion members
        match self {
            Thing::Weapon => None,
            Thing::Projectile => Some((9, Some(19))),
            Thing::Item => Some((17, Some(5))),
            Thing::Debris => Some((18, Some(25))),
            Thing::Prop => Some((25, Some(10))),
        }
    }
}

/// The member table of a class code, where it is known (the player puppet's is [`PLAYER_KINDS`]).
pub fn kinds_of(code: u32) -> Option<&'static [Kind]> {
    Some(match code {
        0x1c003 => &LEGGED_KINDS,
        0x1c004 | 0x1c006 | 0x1c008 => &PUPPET_KINDS,
        0x1c007 => &TURRET_KINDS,
        classes::PLAYER_PUPPET => &PLAYER_KINDS,
        0x11000 => &BRAIN_KINDS,
        0x13001 => &EFFECT_KINDS,
        _ => return Thing::of(code).map(Thing::kinds),
    })
}
