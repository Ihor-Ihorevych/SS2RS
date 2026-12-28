//! A character picks an item up as a tool and throws it (roadmap T09-175): the civilians of the
//! village and the temple's Simbas take the gift a spawner made (`macPickTool`), and the
//! catapult crews of the stadium fights throw health and ammunition up to the player
//! (`macThrowPickedToolAtTargetEntity`); a brain's `CBAThrowPickedTool` does the same at its foe.
//!
//! What the original does (`CPuppetEntity::PickTool`, `docs/re/puppet-tools.md` section 2.2): the
//! entity must be one that can be picked as a tool (an item is, once; it is then marked picked
//! and does nothing in the world), the tool is the generic one of the game parameters, held on
//! the "hands" limb, so a second pick pushes the first out. A held item is at the character's
//! `Hands` attachment. A held tool leaves by a throw (the tool's throw animation, then the item
//! flies on the arc of the thrower's throw description at its target) or, when the holder dies,
//! falls with the body.
//!
//! Unless the script says "immediately" (the second argument of `macPickTool`), the pick
//! animation plays and at its attach-tool event the item flies from where it lies into the hand
//! over the event's period (T09-218). A throw plays the throw animation and the item leaves at
//! its detach-tool event.
//!
//! The character's brain is told (the `ToolPicked` moment, [`crate::ai_moments`]) and its
//! `HasTool("GenericEntity")` terms hold while it holds the item: the civilians' behaviours then
//! go to their `ThrowItem` state, walk up to the player and throw the gift at them
//! (`CBAThrowPickedTool`), so the gift reaches the player the way the original hands it over.
//!
//! **Stand-ins**: the `Hands` attachment is taken at its rest placement (it is the same in the
//! pick and throw clips of the retail characters); a character without it holds the item at its
//! chest; the item keeps its turn; without the pick or throw clip or its event the item is taken
//! or leaves at once (the original throws away a pick it cannot animate); nothing but an item or
//! a prop can be picked (the rest is left unsupported); the tool argument of `macPickTool` is not
//! read (the generic tool's animations and slot are used); a brain's throw with no foe goes to
//! the closest player (the original throws at random without a target).
//!
//! The world holds and moves the item; the arc is the play session's, which knows the gravity
//! ([`GameplayWorld::take_picked_throws`], then [`GameplayWorld::throw_picked_item`]).

use std::collections::BTreeMap;

use ss2_core::math::{Mat4, Vec3};
use ss2_sim::EntityId;

use super::tools_glue::ticks;
use super::{GameplayWorld, TRIGGER_TICK_HZ};
use crate::foe::Foe;
use crate::macros::{ActionOutcome, MacroValue};
use crate::model_clips::BlastKind;
use crate::prop_hulls::bounds_of;
use crate::triggers::GameEvent;

/// An item moved by less than this has not moved, metres.
const MOVED: f32 = 1e-4;
/// The upward speed a dropped item starts with, metres a second: it wakes its body so it falls.
const DROP_SPEED: f32 = 0.01;
/// The pick animation term, throw animation term and attachment slot of the generic tool
/// (`genericentity.ctl`), which a picked entity is held as.
const PICK_TERM: &str = "Pick";
const THROW_TERM: &str = "Throw";
const HAND_SLOT: &str = "Hands";

/// An item on its way into a hand.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
struct Reach {
    /// The macro tick of the pick clip's attach-tool event: it lies still until then.
    at: u64,
    /// How long it flies, seconds.
    period: f32,
    /// Where it lay.
    from: Vec3,
}

/// A throw whose clip plays and whose item has not left the hand yet.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Winding {
    /// The macro tick of the throw clip's detach-tool event.
    detach: u64,
    /// The throw.
    throw: PickedThrow,
}

/// A throw of a held item that the play session has yet to launch.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PickedThrow {
    /// The holder.
    pub from: EntityId,
    /// The held item.
    pub item: EntityId,
    /// What it is thrown at.
    pub target: EntityId,
    /// The throw description the script or brain named.
    pub description: Option<String>,
}

/// What the characters hold.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Picks {
    /// Every held item and its holder.
    held: BTreeMap<EntityId, EntityId>,
    /// Throws to launch: the next [`GameplayWorld::take_picked_throws`].
    throws: Vec<PickedThrow>,
    /// The items still on their way into a hand, by item.
    reaching: BTreeMap<EntityId, Reach>,
    /// The throws not yet let go, by holder.
    winding: BTreeMap<EntityId, Winding>,
}

impl Picks {
    /// The item `holder` holds.
    fn item_of(&self, holder: EntityId) -> Option<EntityId> {
        self.held
            .iter()
            .find(|(_, h)| **h == holder)
            .map(|(&item, _)| item)
    }

    /// Put `item` in the hand of `holder`, without the clip and the checks.
    #[cfg(test)]
    pub(super) fn hold_for_test(&mut self, item: EntityId, holder: EntityId) {
        self.held.insert(item, holder);
    }

    /// Whether `item` is in somebody's hand.
    pub(super) fn is_held(&self, item: EntityId) -> bool {
        self.held.contains_key(&item)
    }
}

impl GameplayWorld {
    /// `macPickTool(entity, immediately, tool)` and `macThrowPickedToolAtTargetEntity(description,
    /// target)` of a character; `None` for any other command or receiver, and for an entity that
    /// cannot be picked here (the caller counts it unsupported).
    pub(super) fn pick_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if !matches!(name, "macPickTool" | "macThrowPickedToolAtTargetEntity") {
            return None;
        }
        // An action on a character that is gone does nothing (a null handle).
        if !targets
            .iter()
            .all(|t| self.puppets.contains_key(t) || self.is_gone(*t))
        {
            return None;
        }
        if name == "macPickTool" {
            let item = args.first().and_then(MacroValue::entity);
            if let Some(item) = item
                && !self.is_gone(item)
                && !self.can_be_held(item)
            {
                return None;
            }
            let immediately = matches!(args.get(1), Some(MacroValue::Bool(true)));
            for &holder in targets {
                if let Some(item) = item {
                    self.pick_item(holder, item, immediately);
                }
            }
            return Some(ActionOutcome::Done);
        }
        let description = args
            .first()
            .and_then(MacroValue::as_str)
            .filter(|d| !d.is_empty())
            .map(str::to_string);
        let target = args.get(1).and_then(MacroValue::entity);
        for &holder in targets {
            // The default target is the character's foe.
            let target = target.or_else(|| self.foe_entity(holder));
            if let Some(target) = target {
                self.queue_picked_throw(holder, target, description.clone());
            }
        }
        Some(ActionOutcome::Done)
    }

    /// Whether `id` is something a character can have in its hand: an item, or a prop in one piece.
    fn can_be_held(&self, id: EntityId) -> bool {
        self.items.contains_key(&id) || self.props.get(&id).is_some_and(|p| p.present())
    }

    /// Character `holder` takes `item` in its hand. Nothing happens for a dead holder, an item
    /// that is gone or one somebody holds already; what the holder held before drops. Unless
    /// `immediately`, the pick clip plays and brings the item to the hand.
    fn pick_item(&mut self, holder: EntityId, item: EntityId, immediately: bool) {
        if !self.puppets.get(&holder).is_some_and(|p| p.alive)
            || !self.can_be_held(item)
            || self.picks.is_held(item)
            || self.props.get(&item).is_some_and(|p| p.carried)
        {
            return;
        }
        if let Some(old) = self.picks.item_of(holder) {
            self.drop_item(old);
        }
        self.picks.held.insert(item, holder);
        if let Some(prop) = self.props.get_mut(&item) {
            prop.carried = true;
            prop.loose = None;
        }
        let params = self
            .puppets
            .get(&holder)
            .and_then(|p| p.model_params().map(str::to_owned));
        let clip = (!immediately)
            .then(|| self.tool_clip(params.as_deref(), PICK_TERM, BlastKind::AttachTool))
            .flatten();
        match (clip, self.held_middle(item)) {
            (Some((clip, seconds, event)), Some(from)) => {
                self.play_tool_clip(holder, &clip, seconds);
                let reach = Reach {
                    at: self.anims.clock + ticks(event.seconds),
                    period: event.period,
                    from,
                };
                self.picks.reaching.insert(item, reach);
            }
            _ => self.carry_item(item, holder),
        }
        // The brain hears it (`ToolPicked`) and its `HasTool` terms see it.
        if let Some(p) = self.puppets.get_mut(&holder) {
            p.moments.note_tool_picked();
        }
    }

    /// Ask for a throw of what `holder` holds at `target`: its throw clip plays first. A second
    /// request while it does is ignored.
    fn queue_picked_throw(
        &mut self,
        holder: EntityId,
        target: EntityId,
        description: Option<String>,
    ) {
        let Some(item) = self.picks.item_of(holder) else {
            return;
        };
        if self.picks.winding.contains_key(&holder) {
            return;
        }
        let throw = PickedThrow {
            from: holder,
            item,
            target,
            description,
        };
        let params = self
            .puppets
            .get(&holder)
            .and_then(|p| p.model_params().map(str::to_owned));
        match self.tool_clip(params.as_deref(), THROW_TERM, BlastKind::DetachTool) {
            Some((clip, seconds, event)) => {
                self.play_tool_clip(holder, &clip, seconds);
                // A pick still on its way ends in the hand.
                self.picks.reaching.remove(&item);
                let detach = self.anims.clock + ticks(event.seconds);
                let winding = Winding { detach, throw };
                self.picks.winding.insert(holder, winding);
            }
            None => self.picks.throws.push(throw),
        }
    }

    /// The entity `holder` has as its foe.
    fn foe_entity(&self, holder: EntityId) -> Option<EntityId> {
        match self.puppets.get(&holder)?.blackboard.foe? {
            Foe::Player(index) => {
                let slot = self.ai_player_slots.get(index).copied();
                slot.or_else(|| u32::try_from(index).ok())
                    .map(super::player_entity_id)
            }
            Foe::Puppet(id) => Some(id),
        }
    }

    /// Where the `Hands` attachment of `holder` is in the world; `None` when its model's is not
    /// known.
    fn hand_of(&self, holder: EntityId) -> Option<Vec3> {
        let p = self.puppets.get(&holder)?;
        let (clips, _) = self.anims.puppet_clips.get(p.model_params()?)?;
        let hand = clips.rest_attachment(HAND_SLOT)?;
        Some(p.world_from_model().transform_point3(hand.position))
    }

    /// The point of `item` a hand holds: an item's origin, a prop's middle.
    fn held_middle(&self, item: EntityId) -> Option<Vec3> {
        match self.props.get(&item) {
            Some(prop) => Some(bounds_of(prop.hulls()).map_or(prop.position, |b| b.center())),
            None => self.items.get(&item).map(|i| i.position),
        }
    }

    /// Where the held `item` is, for the arc of its throw; `None` when nobody holds it or the
    /// holder has no hand attachment.
    #[must_use]
    pub fn held_item_point(&self, item: EntityId) -> Option<Vec3> {
        self.hand_of(*self.picks.held.get(&item)?)?;
        self.held_middle(item)
    }

    /// Put `item` where `holder` carries it, and move what shows it.
    fn carry_item(&mut self, item: EntityId, holder: EntityId) {
        let chest = self.puppets.get(&holder).map(|p| p.shoot_target());
        if let Some(at) = self.hand_of(holder).or(chest) {
            self.move_item(item, at);
        }
    }

    /// Keep `item`, on its way to `holder`, where its flight has it; the scripts hear
    /// `ToolPicked` when it arrives.
    fn reach_item(&mut self, item: EntityId, holder: EntityId, reach: Reach) {
        let now = self.anims.clock;
        if now < reach.at {
            return;
        }
        let Some(hand) = self
            .hand_of(holder)
            .or_else(|| self.puppets.get(&holder).map(|p| p.shoot_target()))
        else {
            return;
        };
        let seconds = (now - reach.at) as f32 / TRIGGER_TICK_HZ as f32;
        let t = if reach.period > 0.0 {
            (seconds / reach.period).min(1.0)
        } else {
            1.0
        };
        self.move_item(item, reach.from.lerp(hand, t));
        if t >= 1.0 {
            self.picks.reaching.remove(&item);
            self.triggers.send_after(
                GameEvent::Named {
                    name: "ToolPicked".to_string(),
                    object: Some(holder),
                },
                0.0,
                TRIGGER_TICK_HZ,
            );
        }
    }

    /// Move `item` (and what shows it) to `at`.
    fn move_item(&mut self, item: EntityId, at: Vec3) {
        if let Some(prop) = self.props.get_mut(&item) {
            let middle = bounds_of(prop.hulls()).map_or(prop.position, |b| b.center());
            let shift = at - middle;
            if shift.length() > MOVED {
                prop.shift(shift);
                self.items_revision += 1;
            }
            return;
        }
        let Some(runtime) = self.items.get_mut(&item) else {
            return;
        };
        let shift = at - runtime.position;
        if shift.length() <= MOVED {
            return;
        }
        runtime.position = at;
        runtime.model_transform = Mat4::from_translation(shift) * runtime.model_transform;
        self.items_revision += 1;
        if let Ok(mut transform) = self.model.world_transform(item) {
            transform.translation = at.to_array();
            let _ = self.model.set_world_transform(item, transform);
        }
    }

    /// `item` leaves the hand where it is and falls.
    fn drop_item(&mut self, item: EntityId) {
        self.release_item(item, Vec3::new(0.0, DROP_SPEED, 0.0));
    }

    /// Keep the held items in their holders' hands, and let go of those whose holder died. Part
    /// of [`Self::step_items`]. A brain's throw is queued here too.
    pub(super) fn step_picks(&mut self) {
        let asked: Vec<(EntityId, String)> = self
            .puppets
            .values_mut()
            .filter_map(|p| Some((p.entity, p.actions.take_picked_throw()?)))
            .collect();
        for (holder, description) in asked {
            let target = self.foe_entity(holder).or_else(|| {
                let from = self.puppets.get(&holder)?.position;
                self.closest_player(from, f32::MAX)
            });
            if let Some(target) = target {
                let description = Some(description).filter(|d| !d.is_empty());
                self.queue_picked_throw(holder, target, description);
            }
        }
        let now = self.anims.clock;
        let due: Vec<EntityId> = self
            .picks
            .winding
            .iter()
            .filter(|(_, w)| w.detach <= now)
            .map(|(&holder, _)| holder)
            .collect();
        for holder in due {
            if let Some(winding) = self.picks.winding.remove(&holder) {
                self.picks.throws.push(winding.throw);
            }
        }
        let held: Vec<(EntityId, EntityId)> =
            self.picks.held.iter().map(|(&i, &h)| (i, h)).collect();
        for (item, holder) in held {
            if !self.can_be_held(item) {
                self.picks.held.remove(&item);
                self.picks.reaching.remove(&item);
                self.picks.winding.remove(&holder);
            } else if self.puppets.get(&holder).is_some_and(|p| p.alive) {
                match self.picks.reaching.get(&item).copied() {
                    Some(reach) => self.reach_item(item, holder, reach),
                    None => self.carry_item(item, holder),
                }
            } else {
                self.drop_item(item);
            }
        }
    }

    /// The throws asked for since the last call.
    pub fn take_picked_throws(&mut self) -> Vec<PickedThrow> {
        std::mem::take(&mut self.picks.throws)
    }

    /// Whether `item` is in a character's hand.
    #[must_use]
    pub fn is_item_held(&self, item: EntityId) -> bool {
        self.picks.is_held(item)
    }

    /// Let go of `item` with `velocity`: it flies as a thrown item does, then lies where it
    /// lands. `false` when nobody held it.
    pub fn release_item(&mut self, item: EntityId, velocity: Vec3) -> bool {
        let Some(holder) = self.picks.held.remove(&item) else {
            return false;
        };
        self.picks.reaching.remove(&item);
        self.picks.winding.remove(&holder);
        if let Some(p) = self.puppets.get_mut(&holder) {
            p.moments.note_picked_tool_gone();
        }
        if let Some(prop) = self.props.get_mut(&item) {
            prop.carried = false;
            prop.tumbling = true;
            self.drop_prop(item, velocity);
        }
        if let Some(runtime) = self.items.get_mut(&item) {
            runtime.body.launch(velocity, false);
            runtime.thrown = true;
            self.items_revision += 1;
        }
        true
    }

    /// The play session threw `item` from `holder`: it leaves the hand with `velocity`, and the
    /// scripts hear `ToolThrown` from the thrower.
    pub fn throw_picked_item(&mut self, holder: EntityId, item: EntityId, velocity: Vec3) -> bool {
        if !self.release_item(item, velocity) {
            return false;
        }
        self.triggers.send_after(
            GameEvent::Named {
                name: "ToolThrown".to_string(),
                object: Some(holder),
            },
            0.0,
            super::TRIGGER_TICK_HZ,
        );
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use ss2_core::math::Quat;
    use ss2_sim::{Record, RecordValue, Transform};

    use super::*;
    use crate::model_attach::Placement;
    use crate::model_clips::{BlastEvent, Clip, ModelClips};

    fn puppet_at(id: u32, position: [f32; 3]) -> Record {
        Record {
            placement: Some(Transform::from_translation(position)),
            ..Record::new(id, "SLeggedCharacterEntity")
        }
        .member(
            "CEntityProperties",
            "4",
            RecordValue::Text("Civilian".into()),
        )
        .member("CEntity", "1", RecordValue::Int(id.into()))
        .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
        .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
        .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
        .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
        .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(0))
    }

    /// A world with two characters and a health item lying at `at`.
    fn scene(at: Vec3) -> (GameplayWorld, EntityId, EntityId, EntityId) {
        let mut world = GameplayWorld::new();
        let report = world.spawn_records(&[
            puppet_at(1, [0.0, 0.0, 0.0]),
            puppet_at(2, [20.0, 0.0, 0.0]),
        ]);
        let giver = report.entities[0].1.unwrap();
        let other = report.entities[1].1.unwrap();
        let item = world
            .throw_item("SHealthItemMEntity", None, at, Vec3::ZERO)
            .expect("an item");
        (world, giver, other, item)
    }

    const PARAMS: &str = "content/test/civilian.ep";
    /// The `Hands` attachment of the test model, in model space.
    const HAND: Vec3 = Vec3::new(0.0, 1.0, -1.0);

    /// [`scene`] whose giver's model has the hand slot, a pick clip that takes hold at 0.2 s for
    /// 0.4 s and a throw clip that lets go at 0.1 s.
    fn animated(at: Vec3) -> (GameplayWorld, EntityId, EntityId, EntityId) {
        let (mut world, giver, other, item) = scene(at);
        let clip = |name: &str, kind, seconds, period| Clip {
            name: name.into(),
            seconds: 0.6,
            blasts: vec![BlastEvent {
                first_pass_only: false,
                kind,
                id: String::new(),
                seconds,
                period,
                places: Vec::new(),
            }],
        };
        let clips = ModelClips::with_full_clips([
            clip("Pick", BlastKind::AttachTool, 0.2, 0.4),
            clip("Throw", BlastKind::DetachTool, 0.1, 0.0),
        ])
        .with_rest_attachments(vec![("Hands".into(), Placement::new(HAND, Quat::IDENTITY))]);
        world.puppet_mut(giver).unwrap().params_path = Some(PARAMS.into());
        world.set_puppet_model_clips(PARAMS, Arc::new(clips), 0.2);
        (world, giver, other, item)
    }

    /// Move the macro clock to `seconds` and the held items with it; the named events sent.
    fn advance(world: &mut GameplayWorld, seconds: f32) -> Vec<String> {
        world.anim_advance(ticks(seconds));
        world.step_picks();
        world
            .triggers
            .drain()
            .delivered
            .into_iter()
            .filter_map(|e| match e {
                GameEvent::Named { name, .. } => Some(name),
                _ => None,
            })
            .collect()
    }

    fn place_of(world: &GameplayWorld, item: EntityId) -> Vec3 {
        world
            .alive_items()
            .find(|i| i.entity == item)
            .unwrap()
            .position
    }

    fn hand_of(world: &GameplayWorld, who: EntityId) -> Vec3 {
        let p = world.puppet(who).unwrap();
        p.world_from_model().transform_point3(HAND)
    }

    #[test]
    fn a_picked_item_waits_for_the_pick_clip_and_flies_into_the_hand() {
        let lies = Vec3::new(3.0, 0.0, 0.0);
        let (mut world, giver, _, item) = animated(lies);
        advance(&mut world, 0.0);
        world.pick_action(&[giver], "macPickTool", &[MacroValue::Entity(item)]);
        assert_eq!(world.macro_animations(giver)[0].clip, "Pick");
        assert!(advance(&mut world, 0.1).is_empty());
        assert!((place_of(&world, item) - lies).length() < 1e-3);
        // Half of the flight.
        advance(&mut world, 0.4);
        let hand = hand_of(&world, giver);
        assert!((place_of(&world, item) - lies.lerp(hand, 0.5)).length() < 0.05);
        assert_eq!(advance(&mut world, 0.7), ["ToolPicked"]);
        assert!((place_of(&world, item) - hand).length() < 1e-3);
        assert!(advance(&mut world, 0.8).is_empty());
    }

    #[test]
    fn a_pick_said_to_be_immediate_puts_the_item_in_the_hand_at_once() {
        let (mut world, giver, _, item) = animated(Vec3::new(3.0, 0.0, 0.0));
        pick(&mut world, giver, item);
        assert!(world.macro_animations(giver).is_empty());
        let hand = hand_of(&world, giver);
        assert!((place_of(&world, item) - hand).length() < 1e-3);
        assert_eq!(world.held_item_point(item), Some(place_of(&world, item)));
    }

    #[test]
    fn a_throw_plays_its_clip_and_lets_go_at_its_event() {
        let (mut world, giver, other, item) = animated(Vec3::new(1.0, 0.0, 0.0));
        advance(&mut world, 0.0);
        pick(&mut world, giver, item);
        let args = [MacroValue::Str(String::new()), MacroValue::Entity(other)];
        world.pick_action(&[giver], "macThrowPickedToolAtTargetEntity", &args);
        assert_eq!(world.macro_animations(giver)[0].clip, "Throw");
        advance(&mut world, 0.05);
        assert!(world.take_picked_throws().is_empty());
        // Asked again while the arm swings: still one throw.
        world.pick_action(&[giver], "macThrowPickedToolAtTargetEntity", &args);
        advance(&mut world, 0.12);
        assert_eq!(world.take_picked_throws().len(), 1);
        advance(&mut world, 0.5);
        assert!(world.take_picked_throws().is_empty());
    }

    #[test]
    fn a_thrower_that_dies_in_the_swing_throws_nothing() {
        let (mut world, giver, other, item) = animated(Vec3::new(1.0, 0.0, 0.0));
        advance(&mut world, 0.0);
        pick(&mut world, giver, item);
        let args = [MacroValue::Str(String::new()), MacroValue::Entity(other)];
        world.pick_action(&[giver], "macThrowPickedToolAtTargetEntity", &args);
        world.puppet_mut(giver).unwrap().alive = false;
        advance(&mut world, 0.05);
        advance(&mut world, 0.5);
        assert!(world.take_picked_throws().is_empty());
        assert!(!world.is_item_held(item));
    }

    fn pick(world: &mut GameplayWorld, who: EntityId, item: EntityId) -> Option<ActionOutcome> {
        world.pick_action(
            &[who],
            "macPickTool",
            &[MacroValue::Entity(item), MacroValue::Bool(true)],
        )
    }

    #[test]
    fn a_character_holds_the_item_it_picks_and_the_item_follows_it() {
        let (mut world, giver, _, item) = scene(Vec3::new(5.0, 0.0, 5.0));
        assert_eq!(pick(&mut world, giver, item), Some(ActionOutcome::Done));
        assert!(world.is_item_held(item));
        let held_at =
            |w: &GameplayWorld| w.alive_items().find(|i| i.entity == item).unwrap().position;
        let chest = world.puppet(giver).unwrap().shoot_target();
        assert!((held_at(&world) - chest).length() < 1e-3);
        // The holder walks on: the item goes with it, and falls no further.
        world.puppet_mut(giver).unwrap().position = Vec3::new(3.0, 0.0, 1.0);
        let revision = world.items_revision();
        world.step_picks();
        let chest = world.puppet(giver).unwrap().shoot_target();
        assert!((held_at(&world) - chest).length() < 1e-3);
        assert!(world.items_revision() > revision, "the drawn item moves");
        assert!(world.is_item_held(item));
    }

    #[test]
    fn the_script_host_picks_and_throws() {
        let (mut world, giver, other, item) = scene(Vec3::new(1.0, 0.0, 0.0));
        let target = MacroValue::Entity(giver);
        let pick = [MacroValue::Entity(item), MacroValue::Bool(true)];
        assert_eq!(
            world.action_for_test(target.clone(), "macPickTool", &pick),
            ActionOutcome::Done
        );
        assert!(world.is_item_held(item));
        let throw = [
            MacroValue::Str("ThrowExact".into()),
            MacroValue::Entity(other),
        ];
        assert_eq!(
            world.action_for_test(target, "macThrowPickedToolAtTargetEntity", &throw),
            ActionOutcome::Done
        );
        assert_eq!(world.take_picked_throws().len(), 1);
        // A character that is gone has no hands: nothing happens, and it is not unsupported.
        world.puppet_mut(giver).unwrap().alive = false;
        world.sync_deaths();
        assert_eq!(
            world.action_for_test(MacroValue::Entity(giver), "macPickTool", &pick),
            ActionOutcome::Done
        );
    }

    #[test]
    fn a_picked_item_cannot_be_taken_again_or_by_the_player() {
        let (mut world, giver, other, item) = scene(Vec3::new(1.0, 0.0, 0.0));
        pick(&mut world, giver, item);
        // Somebody else cannot pick what is held (`CanBePickedAsTool`).
        pick(&mut world, other, item);
        assert_eq!(world.picks.held.get(&item), Some(&giver));
        // A player standing on it gets nothing.
        let mut vitals = crate::player::PlayerVitals::spawn(50.0, 0.0);
        let mut pickups = crate::items::PlayerPickups::new();
        let hull = crate::player_hull::PlayerHull::standing(Vec3::new(1.0, 0.0, 0.0));
        let taken = world.collect_pickups(&hull, &mut vitals, &mut pickups, None);
        assert!(taken.is_empty(), "{taken:?}");
        assert!(world.is_item_held(item));
        // Let go of it and it is there to take.
        assert!(world.release_item(item, Vec3::ZERO));
        let taken = world.collect_pickups(&hull, &mut vitals, &mut pickups, None);
        assert_eq!(taken.len(), 1);
    }

    #[test]
    fn a_second_pick_makes_the_first_item_fall() {
        let (mut world, giver, _, first) = scene(Vec3::new(1.0, 0.0, 0.0));
        let second = world
            .throw_item(
                "SHealthItemMEntity",
                None,
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::ZERO,
            )
            .unwrap();
        pick(&mut world, giver, first);
        pick(&mut world, giver, second);
        assert!(!world.is_item_held(first));
        assert!(world.is_item_held(second));
        let dropped = world.alive_items().find(|i| i.entity == first).unwrap();
        assert!(dropped.body.velocity().y > 0.0, "it is awake and falls on");
    }

    #[test]
    fn what_cannot_be_picked_is_left_to_the_unsupported_count() {
        let (mut world, giver, _, _) = scene(Vec3::ZERO);
        // A character is no item: not taken here.
        assert_eq!(pick(&mut world, giver, giver), None);
        // A null item or a null holder does nothing, as in the original.
        let none = world.pick_action(&[giver], "macPickTool", &[MacroValue::Null]);
        assert_eq!(none, Some(ActionOutcome::Done));
        assert_eq!(
            world.pick_action(&[giver], "macSomething", &[]),
            None,
            "another command"
        );
    }

    #[test]
    fn a_script_throw_goes_to_its_target_with_its_description_and_the_foe_by_default() {
        let (mut world, giver, other, item) = scene(Vec3::new(1.0, 0.0, 0.0));
        // Nothing held: nothing to throw.
        let args = [
            MacroValue::Str("ThrowExact".into()),
            MacroValue::Entity(other),
        ];
        world.pick_action(&[giver], "macThrowPickedToolAtTargetEntity", &args);
        assert!(world.take_picked_throws().is_empty());
        pick(&mut world, giver, item);
        world.pick_action(&[giver], "macThrowPickedToolAtTargetEntity", &args);
        assert_eq!(
            world.take_picked_throws(),
            vec![PickedThrow {
                from: giver,
                item,
                target: other,
                description: Some("ThrowExact".into()),
            }]
        );
        // No target: the foe; no foe either: nothing.
        let default = [MacroValue::Str(String::new())];
        world.pick_action(&[giver], "macThrowPickedToolAtTargetEntity", &default);
        assert!(world.take_picked_throws().is_empty());
        world.puppet_mut(giver).unwrap().blackboard.foe = Some(Foe::Puppet(other));
        world.pick_action(&[giver], "macThrowPickedToolAtTargetEntity", &default);
        let thrown = world.take_picked_throws();
        assert_eq!(thrown.len(), 1);
        assert_eq!(
            (thrown[0].target, thrown[0].description.clone()),
            (other, None)
        );
    }

    #[test]
    fn a_thrown_item_leaves_the_hand_and_flies() {
        let (mut world, giver, _, item) = scene(Vec3::new(1.0, 0.0, 0.0));
        pick(&mut world, giver, item);
        let v = Vec3::new(4.0, 6.0, 0.0);
        assert!(world.throw_picked_item(giver, item, v));
        assert!(!world.is_item_held(item));
        let flying = world.alive_items().find(|i| i.entity == item).unwrap();
        assert_eq!(flying.body.velocity(), v);
        // It cannot be thrown twice.
        assert!(!world.throw_picked_item(giver, item, v));
    }

    #[test]
    fn the_item_of_a_character_that_dies_falls_to_the_ground() {
        let (mut world, giver, _, item) = scene(Vec3::new(1.0, 0.0, 0.0));
        pick(&mut world, giver, item);
        world.puppet_mut(giver).unwrap().alive = false;
        world.step_picks();
        assert!(!world.is_item_held(item));
        assert!(world.alive_items().any(|i| i.entity == item));
    }

    #[test]
    fn a_brain_that_throws_its_picked_tool_throws_at_its_foe() {
        let (mut world, giver, other, item) = scene(Vec3::new(1.0, 0.0, 0.0));
        pick(&mut world, giver, item);
        let puppet = world.puppet_mut(giver).unwrap();
        puppet.blackboard.foe = Some(Foe::Puppet(other));
        puppet.actions.request_picked_throw("ThrowItem".into());
        world.step_picks();
        let thrown = world.take_picked_throws();
        assert_eq!(thrown.len(), 1);
        assert_eq!(thrown[0].target, other);
        assert_eq!(thrown[0].description.as_deref(), Some("ThrowItem"));
        // The request was taken: no second throw on the next tick.
        world.step_picks();
        assert!(world.take_picked_throws().is_empty());
    }
}
