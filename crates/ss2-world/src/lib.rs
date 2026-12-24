//! ss2-world — level instance, navigation, triggers and mechanisms (track T07).
//!
//! - [`collision`]: the static collision world of a level.
//! - [`load`]: loading a level's files into a [`scene::LevelScene`] ([`load::load_level`]).
//! - [`nav`]: pathfinding over a level's authored navigation mesh ([`nav::NavGraph`], T07-051).
//! - [`scene`]: one loaded level as plain data ([`scene::LevelScene`], RFC 0013).

pub mod collision;
pub mod load;
pub mod mod_refs;
pub mod nav;
mod own_hulls;
pub mod scene;
pub mod solid_boxes;
