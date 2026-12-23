//! ss2-format-cb — the `.cb` character behaviour files (roadmap T09-063; specs `docs/re/ai.md`,
//! `behavior-action-choice.md`, `behavior-action-classes.md`, `behavior-validity-terms.md`,
//! `brain-movement.md`).
//!
//! A `.cb` file is **the engine's generic CTSEMETA container** (format 8, one `CResourceFile` with
//! one shared root of class `CCharacterBehavior`), exactly like `.ep`/`.rsc`/`.ctl`: the generic
//! tree decoder of `ss2-format-ep` ([`ss2_format_ep::ParamTree`]) does the byte work and this
//! crate maps the decoded object tree onto typed structs. No byte parser lives here.
//!
//! What a character's behaviour is, top down:
//!
//! - [`CharacterBehavior`]: identity, alignment, three ranges, the **behaviour-wide**
//!   [`MomentHandler`] and the [`State`]s (`Default`, `Shooter`, ...).
//! - A [`State`] has its own [`MomentHandler`] and three **band lists**, one per [`Medium`]
//!   ([`State::bands`]), ascending by distance. A [`Band`] is a distance shell around the foe: an
//!   outer distance, a [`Mover`], the think-period [`Graph`], the five velocity multipliers and
//!   its own [`MomentHandler`].
//! - A [`MomentHandler`] maps a [`Moment`] (`Action`, `Idle`, `Damage`, ...) to an
//!   [`ActionList`]: weighted [`Action`]s, each with an optional validity [`Term`] and an
//!   [`ActionKind`] (shoot, melee, animation, change state, sound, nested list, ...).
//!
//! Classes the reader does not know become [`ActionKind::Unknown`] / [`TermKind::Unknown`] /
//! [`MoverKind::Other`] / [`Graph::Other`] (with their class name) instead of failing the file or
//! disappearing, so a corpus walk can count and list them. A damaged file (a missing member, a
//! wrong member type, a non-null `cb_pcbBasedOnCharacter`) fails with [`ss2_core::Error`].
//!
//! ```
//! # #[allow(dead_code)]
//! # mod fixture { include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../ss2-fuzzkit/src/builders/cb.rs")); }
//! # fn main() -> ss2_core::Result<()> {
//! // `bytes` is the content of a `.cb` file, from the VFS or `std::fs::read`.
//! # let bytes = fixture::behavior_file();
//! use ss2_format_cb::{CharacterBehavior, Medium};
//! let cb = CharacterBehavior::from_bytes(&bytes)?;
//! # assert!(cb.state_named("Default").is_some_and(|(_, s)| !s.bands(Medium::Land).is_empty()));
//! if let Some((_, state)) = cb.state_named("Default") {
//!     for band in state.bands(Medium::Land) {
//!         println!("{} up to {} m", band.name, band.distance);
//!     }
//! }
//! # Ok(())
//! # }
//! ```

mod model;
mod read;

pub use model::{
    Action, ActionKind, ActionList, Band, CharacterBehavior, Graph, LocalMoveAction, Medium,
    Moment, MomentHandler, Mover, MoverKind, ShootAction, State, Term, TermKind, VelocityAdjuster,
};

use ss2_assets::{AssetLoader, LoadContext};
use ss2_core::Result;
use ss2_format_ep::ParamTree;
use ss2_meta::{Container, Decoded};

const WHAT: &str = ".cb character behavior";

/// Read one mover object (`CMoveCharacter` subclass) of another file: a shooting process of an
/// `.ep` file names one (`sp_pmcCharacterMover`) that the brain forces for the series.
///
/// # Errors
/// [`ss2_core::Error::Invalid`] when a member the model needs is missing or of the wrong type.
pub fn mover_from_object(object: &ss2_format_ep::ParamObject) -> Result<Mover> {
    read::read_mover(object)
}

/// The moment handlers a world stores for single placed puppets (`CAIMomentHandler`, what a
/// puppet's `en_hmhMomentHandler` refers to: its own lists, named moments among them), keyed by
/// object id.
///
/// # Errors
/// When the world does not decode or a handler is not shaped like one.
pub fn world_moment_handlers(
    bytes: &[u8],
) -> Result<std::collections::BTreeMap<u32, MomentHandler>> {
    handlers_of(ss2_format_ep::objects_of_class(
        bytes,
        "CAIMomentHandler",
        ".wld moment handler",
    )?)
}

/// [`world_moment_handlers`] of a world already decoded.
///
/// # Errors
/// When a handler is not shaped like one.
pub fn world_moment_handlers_in(
    container: &Container<'_>,
    decoded: &Decoded,
) -> Result<std::collections::BTreeMap<u32, MomentHandler>> {
    handlers_of(ss2_format_ep::objects_of_class_in(
        container,
        decoded,
        "CAIMomentHandler",
        ".wld moment handler",
    )?)
}

fn handlers_of(
    objects: std::collections::BTreeMap<u32, ss2_format_ep::ParamObject>,
) -> Result<std::collections::BTreeMap<u32, MomentHandler>> {
    objects
        .into_iter()
        .map(|(id, o)| Ok((id, read::handler_object(&o)?)))
        .collect()
}

impl CharacterBehavior {
    /// Read a `.cb` file.
    ///
    /// # Errors
    /// [`ss2_core::Error::Invalid`] when the bytes are not a format-8 resource file with exactly
    /// one shared `CCharacterBehavior` root, or a member the model needs is missing or of the
    /// wrong type.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        ss2_meta::read_file(bytes, Self::read_bytes)
    }

    fn read_bytes(bytes: &[u8]) -> Result<Self> {
        let tree = ParamTree::from_bytes(bytes, WHAT)?;
        read::read_behavior(&tree.root)
    }

    /// Every action of the behaviour, in the order handlers are stored: behaviour-wide, then per
    /// state its handler and its bands' handlers (land, air, water). Nested `SBAList` members are
    /// visited too.
    pub fn visit_actions(&self, f: &mut dyn FnMut(&Action)) {
        let handler = |h: &MomentHandler, f: &mut dyn FnMut(&Action)| {
            for list in &h.lists {
                for a in &list.actions {
                    a.visit(f);
                }
            }
        };
        handler(&self.handler, f);
        for state in &self.states {
            handler(&state.handler, f);
            for medium in Medium::ALL {
                for band in state.bands(medium) {
                    handler(&band.handler, f);
                }
            }
        }
    }
}

/// The `.cb` loader: register it with `AssetManager::register_loader` to load
/// [`CharacterBehavior`]. A behaviour references no other file.
#[derive(Clone, Copy, Debug, Default)]
pub struct CbLoader;

impl AssetLoader for CbLoader {
    type Asset = CharacterBehavior;

    fn extensions(&self) -> &[&str] {
        &["cb"]
    }

    fn load(&self, ctx: &mut LoadContext<'_>) -> Result<CharacterBehavior> {
        CharacterBehavior::from_bytes(&ctx.read()?)
    }
}

#[cfg(test)]
mod synthetic;
#[cfg(test)]
mod tests;
