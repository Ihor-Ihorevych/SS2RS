//! ss2-particles — the particle effects of the `.pfx` files, simulated on the CPU (roadmap T04-013).
//!
//! Device-free and **presentation only**: nothing here feeds back into gameplay. The game side keeps the state of its
//! effect entities, explosions and spawn effects; the app turns that state into [`ParticleSystem`] calls, steps the
//! system once per displayed frame and hands [`ParticleSystem::build_frame`]'s quads
//! ([`ss2_render_api::particles::ParticleFrame`]) to the renderer's particle pass.
//!
//! * [`curve`]: the graphs and colour gradients of the effect files, evaluated by the engine's rules.
//! * [`effect`]: the meaning of the files' numbered enumerations (life type, particle shape, orientation, render order,
//!   distance fade).
//! * [`sim`]: one running effect ([`EffectInstance`]): its clock, start/stop/emitting, emitters and particles.
//! * [`system`]: every running effect, the particle budget and the frame of quads.
//!
//! **Where the rules come from.** The behaviour is the original engine's, read in the decompiled `ProcRender.dll` (the
//! effect, effect instance, machine particle effect, emitter shape and particle classes) and `Engine.dll` (graphs,
//! gradients, the particle quad), with the constants read from the retail binaries: the effect's clock and life types,
//! the distance fade, the emission rule (a rate a second, each particle born at its own moment, a count limit for
//! effects that play once), how each emitter shape places a particle and the direction it launches in (away from the
//! pivot, pulled towards an axis), the particle's motion (gravity through its weight, damping, speed and size
//! multipliers, rising, spin with damping, the heading/pitch/banking turn rates), its colour (the first gradient, fixed
//! at birth or cycled at a rate) and opacity (the second gradient's alpha), the atlas frame, the four particle shapes,
//! the render orders, the relative placements and their gravity, and the blend table
//! ([`ss2_render_api::particles::ParticleBlend`]).
//!
//! **Chosen here** (not the original's): the random numbers ([`rng`], per instance and seeded, where the engine uses
//! one global table); the particle budget and the per-emitter cap ([`SystemConfig`]); particles whose birth moment is
//! already past their life are counted but not made; the order of whole emitters (by [`ss2_render_api::transparency`]'s
//! sort, blended farthest first); the sign of a billboard's rotation; a random graph's table.
//!
//! **Not simulated yet** (counted by the census test): the clouds and atomic particle effects (25 of 1,867), particle
//! collision with the world (the engine casts a ray per particle per frame), the distance-dependent level of detail
//! bits beyond the fade, and soft particles.

pub mod curve;
pub mod effect;
pub mod rng;
pub mod sim;
pub mod system;

pub use effect::{LifeType, Orientation, RenderOrder, Shape};
pub use sim::{EffectInstance, Owner, Particle, Placement, RunState};
pub use system::{EffectHandle, ParticleSystem, SystemConfig, UpdateStats};

#[cfg(test)]
mod testfx;

#[cfg(test)]
mod census_tests;
