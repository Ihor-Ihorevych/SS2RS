//! Co-op portals (roadmap T08-084, `CPortalEntity`, `docs/re/door-mover-rules.md` section 10).
//!
//! A script's `Activate` switches a portal on and `Deactivate` off. A player of a team who touches
//! an active portal is moved to the start of the chapter the portal is linked to, at a place of
//! his seat's own around the chapter's marker. Nothing else is asked: it does not matter how far
//! the player is from the others, and the portal is not used up. In single player nobody is moved
//! (the original makes the detector only in multiplayer).
//!
//! The host alone decides; a client sees its player jump, which its prediction snaps to.
//!
//! **Stand-ins.** The detector is an upright cylinder about the portal ([`REACH`], [`BELOW`],
//! [`ABOVE`]) instead of the box of the model's `playerdetector` mechanism. `Deactivate` switches
//! the portal off at once (the original plays the opening backwards). The model is drawn at rest:
//! the `Activate` animation is not played.

use std::collections::BTreeMap;

use ss2_core::math::{Quat, Vec3};
use ss2_sim::{EntityId, Record, RecordValue, SpawnReport};

use super::{ChapterPlacement, GameplayWorld};
use crate::macros::ActionOutcome;

/// The model a portal shows when its record names none.
const MODEL: &str = "Content/SeriousSam2/Models/Generic/Objects/Portal/Portal.mdl";

/// How far from the portal's upright axis a player's feet touch it, metres.
pub const REACH: f32 = 1.5;
/// ... how far below its origin, metres.
pub const BELOW: f32 = 1.0;
/// ... and how far above, metres.
pub const ABOVE: f32 = 3.0;

/// Metres right (+x) and back (+z) of the chapter's marker for seats 0 to 14 and 16; every other
/// seat gets the last spot.
const SPOTS: [(i8, i8); 17] = [
    (-1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
    (1, 0),
    (1, -1),
    (0, -1),
    (-1, -1),
    (-2, -1),
    (-2, 0),
    (-2, 1),
    (-2, 2),
    (-1, 2),
    (0, 2),
    (1, 2),
    (2, 2),
    (0, 0),
];

/// One placed portal.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Portal {
    /// The entities the record refers to; the one that is a chapter is the portal's link.
    links: Vec<Option<EntityId>>,
    model: String,
    active: bool,
}

/// The portals of one world.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Portals(BTreeMap<EntityId, Portal>);

impl Portals {
    /// The record of portal `id`, spawned with the records of `report`.
    pub(super) fn add(&mut self, id: EntityId, record: &Record, report: &SpawnReport) {
        let mut portal = Portal {
            model: MODEL.to_string(),
            ..Portal::default()
        };
        for member in &record.members {
            match &member.value {
                RecordValue::Ref(Some(oid)) => portal.links.push(
                    report
                        .entities
                        .iter()
                        .find(|(o, _)| o == oid)
                        .and_then(|&(_, e)| e),
                ),
                RecordValue::File(path) if path.to_ascii_lowercase().ends_with(".mdl") => {
                    portal.model.clone_from(path);
                }
                _ => {}
            }
        }
        self.0.insert(id, portal);
    }

    /// `Activate`/`Deactivate`.
    pub(super) fn action(&mut self, targets: &[EntityId], name: &str) -> Option<ActionOutcome> {
        let active = match name {
            "Activate" => true,
            "Deactivate" => false,
            _ => return None,
        };
        for target in targets {
            if let Some(portal) = self.0.get_mut(target) {
                portal.active = active;
            }
        }
        Some(ActionOutcome::Done)
    }
}

impl GameplayWorld {
    /// Whether portal `id` is switched on (`false` for anything else).
    #[must_use]
    pub fn portal_active(&self, id: EntityId) -> bool {
        self.flow.portals.0.get(&id).is_some_and(|p| p.active)
    }

    /// Every portal as it is drawn: its entity, model and placement.
    #[must_use]
    pub fn portal_models(&self) -> Vec<(EntityId, &str, ss2_core::math::Mat4)> {
        self.flow
            .portals
            .0
            .iter()
            .filter_map(|(&id, portal)| {
                let t = self.model.world_transform(id).ok()?;
                let matrix = ss2_core::math::Mat4::from_rotation_translation(
                    Quat::from_array(t.rotation).normalize(),
                    Vec3::from_array(t.translation),
                );
                Some((id, portal.model.as_str(), matrix))
            })
            .collect()
    }

    /// Where the player of seat `slot` goes if his feet are at `feet`: `None` when no active
    /// portal is there, or it leads nowhere.
    pub(crate) fn portal_destination(&self, feet: Vec3, slot: u8) -> Option<ChapterPlacement> {
        self.flow
            .portals
            .0
            .iter()
            .filter(|(_, p)| p.active)
            .find_map(|(&id, portal)| {
                let at = Vec3::from_array(self.model.world_transform(id).ok()?.translation);
                let from = feet - at;
                let flat = from.x * from.x + from.z * from.z;
                if flat > REACH * REACH || from.y < -BELOW || from.y > ABOVE {
                    return None;
                }
                let chapter = portal
                    .links
                    .iter()
                    .flatten()
                    .find(|&&c| self.chapters.contains(c))?;
                let mut place = self.chapter_placement(*chapter)?;
                let turn = self.model.world_transform(*chapter).ok()?.rotation;
                let (right, back) = SPOTS.get(usize::from(slot)).copied().unwrap_or((2, 2));
                place.position += Quat::from_array(turn).normalize()
                    * Vec3::new(f32::from(right), 0.0, f32::from(back));
                Some(place)
            })
    }
}
