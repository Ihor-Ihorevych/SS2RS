//! Co-op portals (roadmap T08-084, `CPortalEntity`, `docs/re/door-mover-rules.md` section 10).
//!
//! A script's `Activate` switches a portal on and `Deactivate` off. A player of a team who touches
//! an active portal is moved to the start of the chapter the portal is linked to, at a place of
//! his seat's own around the chapter's marker. Nothing else is asked: it does not matter how far
//! the player is from the others, and the portal is not used up. In single player there are no
//! portals: `Activate` does nothing there.
//!
//! The host alone decides; a client sees its player jump, which its prediction snaps to.
//!
//! A portal is in the ground until it is switched on (T08-125). The level file has every one of them
//! standing, but the original shuts every entity down as a level or a chapter starts, and a portal
//! that is shut down goes 5 m under. `Activate` plays the model's animation of that name (the portal
//! comes up out of the ground), and `Deactivate` plays it backwards (it goes down and stays there).
//! How far it has got is in every snapshot, so a player who joins later sees it as it is (T08-085).
//! One that a script switched on while a host was still alone comes up when the second player joins.
//!
//! What a player has to touch is the hull of the model's mechanism (a doorway as wide as the
//! portal, a metre deep), so walking past a portal does nothing.
//!
//! **Stand-ins.** The hull comes up with the portal in a straight line, not on its bone. A model
//! without one that can be read has an upright cylinder ([`REACH`], [`BELOW`], [`ABOVE`]).
//! `Deactivate` switches the portal off at once, not at the end of its animation.

use std::collections::BTreeMap;

use ss2_core::math::{Quat, Vec3};
use ss2_sim::{EntityId, Record, RecordValue, SpawnReport};
use ss2_vfs::{Vfs, VfsPath};

use super::{ChapterPlacement, GameplayWorld};
use crate::macros::ActionOutcome;
use crate::player_hull::{PLAYER_HULL_RADIUS, PlayerHull};
use crate::prop_hulls::{DEFAULT_MECHANISM, PropMechanism, TemplateHull};

/// The model a portal shows when its record names none.
const MODEL: &str = "Content/SeriousSam2/Models/Generic/Objects/Portal/Portal.mdl";

/// How far from the portal's upright axis a player's feet touch it, metres.
pub const REACH: f32 = 1.5;
/// ... how far below its origin, metres.
pub const BELOW: f32 = 1.0;
/// ... and how far above, metres.
pub const ABOVE: f32 = 3.0;

/// How deep a player's body has to be in the hull, metres: one that is still in the ground does not
/// touch the feet of who stands on it.
const SKIN: f32 = 0.01;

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
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Portal {
    /// The entities the record refers to; the one that is a chapter is the portal's link.
    links: Vec<Option<EntityId>>,
    model: String,
    /// What a player touches, where the portal stands; empty until the model is read.
    detector: Vec<TemplateHull>,
    active: bool,
    /// How far the `Activate` animation is, 0 (in the ground) to 1 (standing).
    open: f32,
    /// How long it takes, seconds; 0 while the app has not said.
    seconds: f32,
    /// Switched on or off since the last step: the animation starts anew.
    switched: bool,
}

impl Default for Portal {
    fn default() -> Self {
        Self {
            links: Vec::new(),
            model: MODEL.to_string(),
            detector: Vec::new(),
            active: false,
            open: 0.0,
            seconds: 0.0,
            switched: false,
        }
    }
}

impl Portal {
    /// Whether a player with the body `player` touches the portal standing at `at`, turned by `turn`.
    fn touched(&self, player: &PlayerHull, at: Vec3, turn: Quat) -> bool {
        if self.detector.is_empty() {
            let from = player.feet - at;
            let flat = from.x * from.x + from.z * from.z;
            return flat <= REACH * REACH && (-BELOW..=ABOVE).contains(&from.y);
        }
        let hulls = || self.detector.iter().map(|h| h.place(at, turn, 1.0));
        let (low, high) = hulls().fold((f32::MAX, f32::MIN), |(low, high), hull| {
            let bounds = hull.bounds();
            (low.min(bounds.min.y), high.max(bounds.max.y))
        });
        // How far it is still in the ground.
        let sunk = Vec3::Y * ((high - low) * (1.0 - self.open));
        let (low, high) = player.axis();
        hulls().any(|hull| {
            (0..=8).any(|i| {
                let point = low.lerp(high, i as f32 / 8.0) + sunk;
                hull.distance(point) < PLAYER_HULL_RADIUS - SKIN
            })
        })
    }

    fn step(&mut self, dt: f32) {
        if std::mem::take(&mut self.switched) {
            self.open = if self.active { 0.0 } else { 1.0 };
        }
        let way = if self.active { dt } else { -dt };
        self.open = (self.open + way / self.seconds.max(1e-3)).clamp(0.0, 1.0);
    }
}

/// The portals of one world.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Portals(BTreeMap<EntityId, Portal>);

impl Portals {
    /// The record of portal `id`, spawned with the records of `report`.
    pub(super) fn add(&mut self, id: EntityId, record: &Record, report: &SpawnReport) {
        let mut portal = Portal::default();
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
                portal.switched = true;
            }
        }
        Some(ActionOutcome::Done)
    }

    /// `dt` seconds of their animations.
    pub(super) fn step(&mut self, dt: f32) {
        for portal in self.0.values_mut() {
            portal.step(dt);
        }
    }

    /// A lone player sees none: they are in the ground, and one that is switched on comes up when
    /// there is a team.
    pub(super) fn rest(&mut self) {
        for portal in self.0.values_mut() {
            portal.open = 0.0;
            portal.switched = portal.active;
        }
    }

    /// Which are on and how far each is, for a snapshot.
    pub(super) fn net(&self) -> Vec<(EntityId, bool, f32)> {
        self.0
            .iter()
            .map(|(&id, p)| (id, p.active, p.open))
            .collect()
    }

    /// Make them what [`Self::net`] of the host says.
    pub(super) fn apply(&mut self, net: &[(EntityId, bool, f32)]) {
        for &(id, active, open) in net {
            if let Some(portal) = self.0.get_mut(&id)
                && open.is_finite()
            {
                (portal.active, portal.open) = (active, open.clamp(0.0, 1.0));
            }
        }
    }
}

impl GameplayWorld {
    /// Read what a player touches of every portal from its model in `vfs`. Called by
    /// [`Self::resolve_enemy_attacks`].
    pub(super) fn resolve_portals(&mut self, vfs: &dyn Vfs) {
        let file = |path: &str| vfs.read(&VfsPath::new(path).ok()?).ok();
        for portal in self.flow.portals.0.values_mut() {
            let mechanism = file(&portal.model)
                .and_then(|bytes| PropMechanism::read(&bytes, DEFAULT_MECHANISM, &file).ok());
            if let Some(mechanism) = mechanism {
                portal.detector = mechanism.hulls;
            }
        }
    }

    /// What a player touches of portal `id`, for the tests.
    #[cfg(test)]
    pub(crate) fn set_portal_detector(&mut self, id: EntityId, hulls: Vec<TemplateHull>) {
        if let Some(portal) = self.flow.portals.0.get_mut(&id) {
            portal.detector = hulls;
        }
    }

    /// Whether portal `id` is switched on (`false` for anything else).
    #[must_use]
    pub fn portal_active(&self, id: EntityId) -> bool {
        self.flow.portals.0.get(&id).is_some_and(|p| p.active)
    }

    /// How far the `Activate` animation of portal `id` is, 0 (in the ground) to 1 (standing); `None` for anything else.
    #[must_use]
    pub fn portal_open(&self, id: EntityId) -> Option<f32> {
        self.flow.portals.0.get(&id).map(|p| p.open)
    }

    /// The `Activate` animation of portal `id` takes `seconds`.
    pub fn set_portal_anim_len(&mut self, id: EntityId, seconds: f32) {
        if let Some(portal) = self.flow.portals.0.get_mut(&id) {
            portal.seconds = seconds;
        }
    }

    /// `dt` seconds of the portals' animations, for a team.
    pub(crate) fn step_portal_looks(&mut self, dt: f32) {
        self.flow.portals.step(dt);
    }

    /// The portals of a lone player: none of them shows (T08-125).
    pub(crate) fn rest_portals(&mut self) {
        self.flow.portals.rest();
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

    /// Where the player of seat `slot` goes if his body is `player`: `None` when it touches no
    /// active portal, or that leads nowhere.
    pub(crate) fn portal_destination(
        &self,
        player: &PlayerHull,
        slot: u8,
    ) -> Option<ChapterPlacement> {
        self.flow
            .portals
            .0
            .iter()
            .filter(|(_, p)| p.active)
            .find_map(|(&id, portal)| {
                let place = self.model.world_transform(id).ok()?;
                let turn = Quat::from_array(place.rotation).normalize();
                if !portal.touched(player, Vec3::from_array(place.translation), turn) {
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
