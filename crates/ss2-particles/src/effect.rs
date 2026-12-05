//! The meaning of the effect files' numbered enumerations, as the engine's particle code uses them (read in the decompiled
//! `ProcRender.dll`: the effect, machine particle effect and particle classes). The names are this crate's; the numbers
//! and what each does are the original's.

use ss2_format_fx::pfx::{Effect, ParticleEffect, ParticleKind};

use crate::curve;

/// How an effect lives (`CEffect.12`, `EffectLifeType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifeType {
    /// 0 (410 files): plays once. Each particle effect emits during the effect's duration (after its own start delay)
    /// and at most its particle count; the effect stops emitting for good once the duration and the longest start
    /// delay have passed.
    Once,
    /// 1 (178 files): loops. The effect's clock starts again at the end of its duration, the emitters go on, and the
    /// particle count is not a limit. Not drawn for more than 0.2 s, it holds still instead of catching up.
    Looping,
    /// 2 (16 files): emits for ever; the graphs over the effect's life hold their last value.
    Endless,
}

impl LifeType {
    /// The value of `CEffect.12` (anything else counts as [`LifeType::Endless`], which no file uses).
    pub fn from_raw(v: u32) -> Self {
        match v {
            0 => Self::Once,
            1 => Self::Looping,
            _ => Self::Endless,
        }
    }
}

/// How one particle is drawn (`CMachineParticleEffect.5`, `ParticleShape`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// 0 (1,595): a square facing the camera, its side the particle's size, turned by the particle's rotation.
    Billboard,
    /// 1 (89): a line from the particle back along its velocity, `(1 + stretch x speed) x size` long (`stretch` is
    /// `CParticlesCollision.3`), `size / CMachineParticleEffect.4` wide, facing the camera.
    Line,
    /// 2 (106): a square in the particle's own frame (its direction and up vector), turned by its rotation.
    Oriented,
    /// 3 (52): a trail: each particle's crosswise edge joined to the previous particle's.
    Trail,
}

impl Shape {
    /// The value of `CMachineParticleEffect.5`.
    pub fn from_raw(v: u32) -> Option<Self> {
        Some(match v {
            0 => Self::Billboard,
            1 => Self::Line,
            2 => Self::Oriented,
            3 => Self::Trail,
            _ => return None,
        })
    }
}

/// Which way an emitter faces (`CParticleEffect.11`, `ParticleEffectOrientation`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    /// 0 (588): the world's axes, whatever way the owner faces (smoke that rises straight up from a turned emitter).
    World,
    /// 1 (871): the owner's orientation.
    Owner,
    /// 2: along the owner's velocity.
    Velocity,
    /// 3 (310): along the surface normal the owner gives the effect (a hit's, an explosion's); the owner's
    /// orientation while it gives none.
    Direction,
    /// 4 (98): along the direction of travel mirrored in that surface (the way sparks glance off); the owner's
    /// orientation while it gives none.
    Reflected,
}

impl Orientation {
    /// The value of `CParticleEffect.11` (unknown values keep the owner's orientation, as the engine does).
    pub fn from_raw(v: u32) -> Self {
        match v {
            0 => Self::World,
            2 => Self::Velocity,
            3 => Self::Direction,
            4 => Self::Reflected,
            _ => Self::Owner,
        }
    }
}

/// In which order an emitter's particles are drawn and how a dead one leaves the list (`CParticlesRendering.5`,
/// `RenderOrder`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderOrder {
    /// 0 (1,556): the list order, a dead particle's slot taken by the last one (cheap, unordered).
    Unordered,
    /// 1 (122): oldest first (a dead particle's followers move up).
    OldestFirst,
    /// 2 (63): newest first.
    NewestFirst,
    /// 3 (126): farthest from the camera first.
    BackToFront,
}

impl RenderOrder {
    /// The value of `CParticlesRendering.5`.
    pub fn from_raw(v: u32) -> Self {
        match v {
            1 => Self::OldestFirst,
            2 => Self::NewestFirst,
            3 => Self::BackToFront,
            _ => Self::Unordered,
        }
    }

    /// Whether a dead particle's followers keep their order.
    pub fn keeps_order(self) -> bool {
        matches!(self, Self::OldestFirst | Self::NewestFirst)
    }
}

/// What the distance fade (`CParticleEffect.7`, `DistanceAcceptanceFlags`) applies to: the fade is 1 up to the effect's
/// fade-start distance (`CEffect.10`) and falls to 0 at its fade-end distance (`CEffect.11`), past which the effect is
/// not drawn or moved at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DistanceFade {
    /// Bit 1: the particles' size.
    pub size: bool,
    /// Bit 4: the particles' colour (towards black).
    pub color: bool,
    /// Bit 8 (1,862 of 1,867): the particles' opacity.
    pub alpha: bool,
    /// Bit 16: the emission rate.
    pub rate: bool,
}

impl DistanceFade {
    /// The bits of `CParticleEffect.7`.
    pub fn from_raw(v: u32) -> Self {
        Self {
            size: v & 1 != 0,
            color: v & 4 != 0,
            alpha: v & 8 != 0,
            rate: v & 16 != 0,
        }
    }
}

/// The longest any particle of `effect` can outlive the moment its emission stops: the effect's own "existence time"
/// is its duration plus, over its particle effects, the largest start delay plus particle life (the engine's rule).
pub fn existence_time(effect: &Effect) -> f32 {
    let longest = effect
        .particle_effects
        .iter()
        .map(|p| p.member_8 + particle_max_life(p))
        .fold(0.0, f32::max);
    effect.member_1 + longest
}

/// The longest a particle of `p` lives (the upper bound of its life span; 0 for the kinds this crate does not
/// simulate).
pub fn particle_max_life(p: &ParticleEffect) -> f32 {
    match &p.kind {
        ParticleKind::Machine(m) => curve::max_value(&m.emission.particle_life.max).max(0.0),
        _ => 0.0,
    }
}
