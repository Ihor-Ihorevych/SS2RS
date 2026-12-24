//! The member table shared by every puppet (enemies, NPCs, turrets, vehicles and the player), spec
//! section 6.
//!
//! The descriptor of a puppet class starts with the replicated members of the puppet base class,
//! in this order; a `Vector3f` takes three float slots and a placement (`QuatVect`) seven. The
//! derived classes append their own members after index 81 ([`crate::members`]):
//! [`crate::bits::decode_members`] with this table stops there and keeps what it read before.

use crate::bits::{Kind, Members, decode_members};

/// Member kinds of the puppet base class, by index.
pub const PUPPET_KINDS: [Kind; 82] = {
    use Kind::*;
    [
        U32,  // 0 maximum health
        U32,  // 1 puppet parameter file (string index)
        U32,  // 2 character behaviour file (string index)
        U32,  // 3 alignment
        U32,  // 4 health
        U32,  // 5 armour
        Bool, // 6 rotate on goal point
        Bool, // 7 pass through goal point
        Bool, // 8 goal point reached
        Float, Float, Float,  // 9..11 position when the goal point was set
        Handle, // 12 look target
        Float, Float, Float, // 13..15 goal point
        Float, Float, Float, // 16..18 last reached goal point
        U32,   // 19 move type
        Bool,  // 20 alive
        U32,   // 21 move abilities
        Float, Float, Float, Float, Float, Float, Float, // 22..28 original placement
        U32,   // 29 current mechanism (string index)
        Float, Float, Float, // 30..32 position
        Float, Float, Float, // 33..35 velocity
        Float, // 36 heading
        Float, Float, Float, Float, Float, Float, Float, Float, // 37..44 speed multipliers
        Float, // 45 random seed value
        Handle, U32, U32, U32, // 46..49 ride, riding state, seat, way to seat
        Float, Bool, U32, U32, // 50..53 stretch, avatar view, barrier collision, flags
        Handle, U32, // 54, 55 carried entity, carried part
        Float, Float, Float, Float, Float, Float, Float, // 56..62 grab placement
        U32, Handle, Bool, // 63..65 wanted tool, its picked entity, immediately
        U32, Handle, Bool, // 66..68 the second wanted tool
        Handle, U32, U32, // 69..71 tool to pick up, primary and secondary ammunition
        Float, Handle, U32, // 72..74 maximum altitude, placement entity, death damage type
        Float, Float, Float, Float, Float, Float, Float, // 75..81 death placement
    ]
};

/// Index of the maximum health.
pub const HEALTH_MAX: u8 = 0;
/// Index of the parameter file (a string table index).
pub const PARAMS: u8 = 1;
/// Index of the health.
pub const HEALTH: u8 = 4;
/// Index of the armour.
pub const ARMOR: u8 = 5;
/// Index of the alive flag.
pub const ALIVE: u8 = 20;
/// Index of the current mechanism name (a string table index).
pub const MECHANISM: u8 = 29;
/// First index of the position (x, y, z follow).
pub const POSITION: u8 = 30;
/// First index of the velocity.
pub const VELOCITY: u8 = 33;
/// Index of the heading (radians).
pub const HEADING: u8 = 36;

/// What the stream told about a puppet so far. Members not yet sent are `None`: a create body
/// carries only the members that differ from the class default, and an update only those that
/// differ from the baseline (so a value is absolute, never a delta).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PuppetState {
    /// Maximum health.
    pub health_max: Option<i32>,
    /// Health.
    pub health: Option<i32>,
    /// Armour.
    pub armor: Option<i32>,
    /// Alive flag.
    pub alive: Option<bool>,
    /// String index of the parameter file (`…/Puppets/Enemies/BullSoldier.ep`).
    pub params: Option<u32>,
    /// String index of the current mechanism (`Default`, `Crouch`, `RagdollSimple`, …).
    pub mechanism: Option<u32>,
    /// Position (each axis as last sent).
    pub position: [Option<f32>; 3],
    /// Velocity.
    pub velocity: [Option<f32>; 3],
    /// Heading in radians.
    pub heading: Option<f32>,
}

impl PuppetState {
    /// Applies one body (create or update) and returns the decoded members.
    pub fn apply(&mut self, body: &[u8]) -> Members {
        self.apply_with(body, &PUPPET_KINDS)
    }

    /// [`PuppetState::apply`] with the member table of the puppet's own class.
    pub fn apply_with(&mut self, body: &[u8], kinds: &[Kind]) -> Members {
        let m = decode_members(body, kinds);
        for (i, v) in &m.values {
            let int = v.as_u32().map(|x| x as i32);
            let f = v.as_f32();
            match *i {
                HEALTH_MAX => self.health_max = int,
                PARAMS => self.params = v.as_u32(),
                HEALTH => self.health = int,
                ARMOR => self.armor = int,
                ALIVE => self.alive = v.as_u32().map(|x| x != 0),
                MECHANISM => self.mechanism = v.as_u32(),
                30..=32 => self.position[usize::from(*i - POSITION)] = f,
                33..=35 => self.velocity[usize::from(*i - VELOCITY)] = f,
                HEADING => self.heading = f,
                _ => {}
            }
        }
        m
    }

    /// The position when all three axes are known.
    pub fn position(&self) -> Option<[f32; 3]> {
        match self.position {
            [Some(x), Some(y), Some(z)] => Some([x, y, z]),
            _ => None,
        }
    }
}
