//! Weight plates and carried props in the running level (roadmap T09-158, the rules in
//! [`crate::weights`]): the scripts' motor commands, the plates that move under what is on them,
//! the props that set off the custom detectors they are registered with, and the props the player
//! takes, carries and throws ([`crate::play::PlaySession`] has the keys).
//!
//! **Stand-ins, labelled.** A taken prop turns as [`super::carry_glue`] says, follows the
//! view without a joint (a wall stops it short) and falls as a [`FreeBody`]: swept as its own hulls
//! ([`crate::prop_body`]), and as the ball that fits its smallest side where they are not clear. A prop that is hit or pushed by the walking player moves the same way
//! (T07-068, [`crate::prop_push`]), and so does one that lay on it. A prop on a joint and
//! one with no mechanism cannot be taken. A prop too heavy for the grip to lift (T09-298) is
//! dragged along the floor, not turned, and when let go it is struck where it was held and spins.
//! A puppet weighs what its mechanism does (the player's weight when the model is not read yet).

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_physics::geometry::{Aabb, Ray};
use ss2_physics::query::{ColliderId, QueryFilter, SpatialQuery};
use ss2_sim::EntityId;

use super::{GameplayWorld, Riding, player_entity_id, player_slot_of};
use crate::fluids::{self, Fluid, PropSplash, Soak};
use crate::free_body::{FreeBody, Motion, ROLLING, Wet, solid_filter};
use crate::hull::Hull;
use crate::macros::{ActionOutcome, MacroValue};
use crate::player_hull::PLAYER_HULL_RADIUS;
use crate::prop_body;
use crate::prop_hulls::bounds_of;
use crate::weights::{MotorAxis, ObjectManipulation, PLAYER_MASS, SLIDER_STEP, Slider};

/// How far under the top of a hull a thing's foot may be to stand on it, metres.
const STAND_UNDER: f32 = 0.15;
/// How far over the top (a plate sinking away under it).
const STAND_OVER: f32 = 0.3;
/// A movement smaller than this is not told to the renderer, metres.
const MOVED: f32 = 1.0e-4;
/// The most steps one call moves a plate.
const MAX_STEPS: u32 = 30;

/// The most force the player's grip holds up, newtons (`max carrying mass × 60`,
/// `docs/re/puppet-carry-rides.md` 1.4): a prop heavier than this over the level's gravity cannot
/// be lifted.
fn lift_force(set: ObjectManipulation) -> f32 {
    set.max_carrying_mass * 60.0
}

/// The way that a thing in the hands with its middle at `middle` goes to come by `to` (T09-814): straight there, or towards the
/// `eye` while a wall is in between, until it is past the wall's end. The original's joint pulls a solid body, which no pull
/// brings through a wall. **Stand-in:** only its middle is held back, by the level itself and not by what moves in it; and a
/// thing the eye does not see (left behind a corner, or taken out of what holds it) comes straight.
fn round_the_wall<S: SpatialQuery + ?Sized>(
    physics: &S,
    middle: Vec3,
    to: Vec3,
    eye: Vec3,
) -> Vec3 {
    let level = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    let clear = |way: Vec3| {
        Ray::new(middle, way)
            .and_then(|ray| physics.raycast(&ray, way.length(), &level))
            .is_none()
    };
    let home = eye - middle;
    if !clear(to) && clear(home) { home } else { to }
}

/// The vertical move that keeps a dragged prop, whose hulls are `bounds` and which is moved `by`,
/// on the floor under it: up a step or down the least of `fall` and the drop.
fn floor_follow<S: SpatialQuery + ?Sized>(
    physics: &S,
    id: EntityId,
    bounds: &Aabb,
    by: Vec3,
    fall: f32,
) -> f32 {
    let half = bounds.half_extents().y;
    let from = bounds.center() + Vec3::new(by.x, 0.0, by.z);
    let Some(ray) = Ray::new(from, Vec3::NEG_Y) else {
        return -fall;
    };
    let own = ColliderId(id.to_u64());
    physics
        .raycast(&ray, half + 0.5, &solid_filter())
        .filter(|h| h.collider != Some(own))
        .map_or(-fall, |hit| (half - hit.distance).clamp(-fall, 0.3))
}

/// The spin a heavy prop gets when it is thrown at `velocity` from where it was held: the
/// impulse of a thing the grip cannot carry is applied at the grip, off its middle
/// (`docs/re/puppet-carry-rides.md` 1.7), and that of one whose flags say so. Another prop is struck
/// at its middle and does not turn.
fn off_centre_spin(
    prop: &super::props_glue::PropRuntime,
    velocity: Vec3,
    set: ObjectManipulation,
) -> Vec3 {
    let Some(half) = bounds_of(prop.hulls()).map(|b| b.half_extents()) else {
        return Vec3::ZERO;
    };
    let centred = prop.mass < set.max_carrying_mass && !prop.by_grip;
    if centred || velocity.length() < 1.0e-3 {
        return Vec3::ZERO;
    }
    // The impulse over the moment of inertia of a box, per unit mass: about a third of the sum
    // of the squares of its half sides.
    let inertia = (half.length_squared() / 3.0).max(0.01);
    let spin = prop.grab.cross(velocity) / inertia;
    // The world's axes are the view's: the prop turns the way the throw turns it.
    spin.clamp_length_max(super::carry_glue::TURN_SPEED)
}

/// A generic motor of the level and what its scripts have set.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct MotorState {
    /// The prop it drives.
    source: EntityId,
    /// How the motor (and so its axes) is turned.
    rotation: Quat,
    /// The X, Y and Z axes.
    axes: [MotorAxis; 3],
    /// A script has given it a force: the prop is awake.
    used: bool,
    /// The prop is the motor's second body and the world its first (the gong of
    /// `3_5_bossarena`): with no slider of its own, it slides along the first axis a script
    /// gives a force.
    world_held: bool,
}

/// What scripts have set on the pitch axis (`SetTorqueP`, `SetAngVelocityP`, `SetPositionP`) of
/// the generic motor that drives a hinge platform (`docs/re/bouncer-motor-joint-rules.md` section
/// 4): the three numbers of the axis, in degrees, and whether any setter has come (each wakes the
/// bodies, the motor's own or not).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct HingeDrive {
    /// The torque limit; the axis is a motor only while it is above 0.
    force: f32,
    /// The target angular velocity, degrees per second; with a position, the fastest approach.
    velocity: f32,
    /// The target angle, degrees, if the script set one.
    position: Option<f32>,
    /// A setter has come.
    touched: bool,
}

impl HingeDrive {
    /// Where the motor takes a slab now at `angle` radians and how fast, radians and radians per
    /// second; `None` while it does not hold it (no torque, or a target with no speed to reach it,
    /// which the joint drops). **Stand-in:** a motor with torque and no target position holds the
    /// slab where it is, where the original's turns it at the velocity it was given.
    pub(super) fn hold(&self, angle: f32) -> Option<(f32, f32)> {
        if self.force <= 0.0 {
            return None;
        }
        match self.position {
            Some(p) if self.velocity > 0.0 => Some((p.to_radians(), self.velocity.to_radians())),
            Some(_) => None,
            None => Some((angle, 0.0)),
        }
    }

    /// Whether the motor has been given any number: it then woke the platform, so one it does not
    /// hold falls.
    pub(super) const fn touched(&self) -> bool {
        self.touched
    }
}

/// How far a motor holding a prop to the world lets it go either way, metres (the joint has no
/// limits).
const UNLIMITED: f32 = 1.0e6;

/// The fastest a player comes down on a plate, metres per second: past it he was put there.
const FASTEST_FALL: f32 = 60.0;

/// Whether `foot` is on top of the box from `low` to `high`, `margin` round it.
fn on_top(low: Vec3, high: Vec3, foot: Vec3, margin: f32) -> bool {
    foot.x >= low.x - margin
        && foot.x <= high.x + margin
        && foot.z >= low.z - margin
        && foot.z <= high.z + margin
        && foot.y >= high.y - STAND_UNDER
        && foot.y <= high.y + STAND_OVER
}

impl GameplayWorld {
    /// Register the motor entity `motor` that drives the entity `source`.
    pub(super) fn add_motor(&mut self, motor: EntityId, source: EntityId, world_held: bool) {
        let rotation = self
            .model
            .world_transform(motor)
            .map_or(Quat::IDENTITY, |t| {
                let [x, y, z, w] = t.rotation;
                Quat::from_xyzw(x, y, z, w)
            });
        self.motors.insert(
            motor,
            MotorState {
                source,
                rotation,
                axes: [MotorAxis::default(); 3],
                used: false,
                world_held,
            },
        );
    }

    /// `SetTorqueP`, `SetAngVelocityP`, `SetPositionP` and `SetNoDesiredPosP` of motors that
    /// drive a hinge platform ([`crate::hanging`], T09-529); `None` for anything else.
    fn hinge_motor_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if !matches!(
            name,
            "SetTorqueP" | "SetAngVelocityP" | "SetPositionP" | "SetNoDesiredPosP"
        ) {
            return None;
        }
        let platforms: Vec<EntityId> = targets
            .iter()
            .map(|t| {
                let source = self.motors.get(t)?.source;
                self.props.get(&source)?.swing().is_some().then_some(source)
            })
            .collect::<Option<_>>()?;
        let value = match args.first() {
            Some(MacroValue::Int(v)) => *v as f32,
            Some(MacroValue::Float(v)) => *v as f32,
            _ => 0.0,
        };
        for platform in platforms {
            let drive = self.hinge_drives.entry(platform).or_default();
            match name {
                "SetTorqueP" => drive.force = value,
                "SetAngVelocityP" => drive.velocity = value,
                "SetPositionP" => drive.position = Some(value),
                _ => drive.position = None,
            }
            // Every setter but the one that clears the target wakes the bodies.
            drive.touched |= name != "SetNoDesiredPosP";
        }
        Some(ActionOutcome::Done)
    }

    /// `SetForce`, `SetVelocity`, `SetPosition` and `SetNoDesiredPos` of the X, Y and Z axes of
    /// motors that drive a prop on a slider; `None` for anything else, which stays unsupported.
    pub(super) fn motor_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if let Some(outcome) = self.hinge_motor_action(targets, name, args) {
            return Some(outcome);
        }
        let axis = match name.chars().last()? {
            'X' => 0,
            'Y' => 1,
            'Z' => 2,
            _ => return None,
        };
        let command = &name[..name.len() - 1];
        if !matches!(
            command,
            "SetForce" | "SetVelocity" | "SetPosition" | "SetNoDesiredPos"
        ) || !targets.iter().all(|t| {
            self.motors.get(t).is_some_and(|m| {
                self.props.get(&m.source).is_some_and(|p| {
                    // Before the models are read nothing says yet whether it is on a slider.
                    m.world_held || p.slider.is_some() || self.prop_mechanism(m.source).is_none()
                })
            })
        }) {
            return None;
        }
        let value = match args.first() {
            Some(MacroValue::Int(v)) => *v as f32,
            Some(MacroValue::Float(v)) => *v as f32,
            _ => 0.0,
        };
        for target in targets {
            let Some(motor) = self.motors.get_mut(target) else {
                continue;
            };
            let set = &mut motor.axes[axis];
            match command {
                "SetForce" => set.force = value,
                "SetVelocity" => set.velocity = value,
                "SetPosition" => set.position = Some(value),
                _ => set.position = None,
            }
            motor.used |= set.force > 0.0;
            let (source, line) = (
                motor.source,
                motor.rotation * [Vec3::X, Vec3::Y, Vec3::Z][axis],
            );
            if motor.world_held
                && command == "SetForce"
                && value > 0.0
                && let Some(prop) = self.props.get_mut(&source)
                && prop.slider.is_none()
            {
                prop.slider = Some(Slider::new(line, -UNLIMITED, UNLIMITED));
            }
        }
        Some(ActionOutcome::Done)
    }

    /// `macGetLinearVelocity` of a generic motor: how fast the prop it slides moves, m/s along
    /// the slider (T09-020c: the gong of `3_5` plays its sound while it moves). `None` for
    /// anything that is not a motor.
    pub(super) fn motor_velocity(&self, motor: EntityId) -> Option<Vec3> {
        let source = self.motors.get(&motor)?.source;
        Some(
            self.props
                .get(&source)
                .and_then(|p| p.slider)
                .map_or(Vec3::ZERO, |s| s.axis * s.speed),
        )
    }

    /// The loose props lying on `under`, and on those.
    fn lying_on(&self, under: EntityId) -> Vec<EntityId> {
        let mut found = vec![under];
        let mut next = 0;
        while let Some(&support) = found.get(next) {
            next += 1;
            let Some(top) = self.props.get(&support).and_then(|p| bounds_of(p.hulls())) else {
                continue;
            };
            for (&id, prop) in &self.props {
                if prop.loose.is_none() || prop.carried || !prop.present() || found.contains(&id) {
                    continue;
                }
                let Some(own) = bounds_of(prop.hulls()) else {
                    continue;
                };
                let middle = own.center();
                let foot = Vec3::new(middle.x, own.min.y, middle.z);
                if on_top(top.min, top.max, foot, 0.0) {
                    found.push(id);
                }
            }
        }
        found.remove(0);
        found
    }

    /// The slot of the player who holds the carried prop (T08-052).
    #[must_use]
    pub fn carrier_slot(&self) -> u32 {
        self.carrier_slot
    }

    /// From here on the hands are those of the player in `slot`: what is taken, carried and let go of (T08-164). What the
    /// one before holds stays in his.
    pub fn set_carrier_slot(&mut self, slot: u32) {
        if slot == self.carrier_slot {
            return;
        }
        if let Some(held) = self.carried.take() {
            self.other_hands.insert(self.carrier_slot, held);
        }
        self.carried = self.other_hands.remove(&slot);
        self.carrier_slot = slot;
    }

    /// What the player in `slot` carries.
    #[must_use]
    pub fn carried_by(&self, slot: u32) -> Option<EntityId> {
        if slot == self.carrier_slot {
            self.carried
        } else {
            self.other_hands.get(&slot).copied()
        }
    }

    /// The player in `slot` lets go of what he carries, if anything.
    pub fn empty_hands(&mut self, slot: u32) {
        if self.carried_by(slot).is_some() {
            let before = self.carrier_slot;
            self.set_carrier_slot(slot);
            self.release_prop(Vec3::ZERO);
            self.set_carrier_slot(before);
        }
    }

    /// The player in `slot` was moved by `by` at once, and what he carries comes with him (T09-932).
    pub(crate) fn bring_carried(&mut self, slot: u32, by: Vec3) {
        if by.is_finite()
            && let Some(id) = self.carried_by(slot)
            && let Some(prop) = self.props.get_mut(&id)
        {
            prop.shift(by);
            self.items_revision += 1;
        }
    }

    /// Everyone lets go.
    pub(crate) fn empty_all_hands(&mut self) {
        let mut slots: Vec<u32> = self.other_hands.keys().copied().collect();
        slots.push(self.carrier_slot);
        for slot in slots {
            self.empty_hands(slot);
        }
    }

    /// Say whether the player who holds (or may take) a prop is on proteins.
    pub fn set_carrier_proteins(&mut self, on: bool) {
        self.carrier_proteins = on;
    }

    /// The carrier's limits: the proteins set while that power-up runs.
    #[must_use]
    pub fn carry_limits(&self) -> ObjectManipulation {
        if self.carrier_proteins {
            ObjectManipulation::PROTEINS
        } else {
            ObjectManipulation::PLAYER
        }
    }

    /// The mass of what the player `id` has in his hands, kilograms.
    fn carried_mass(&self, id: EntityId) -> f32 {
        player_slot_of(id)
            .and_then(|slot| self.carried_by(slot))
            .and_then(|id| self.props.get(&id))
            .map_or(0.0, |p| p.mass)
    }

    /// Move every weight plate on by `dt` seconds under its motor and what is on it.
    pub(super) fn step_plates(&mut self, dt: f32) {
        if !(dt > 0.0 && dt.is_finite()) {
            return;
        }
        let plates: std::collections::BTreeSet<EntityId> = self
            .motors
            .values()
            .filter(|m| m.used)
            .map(|m| m.source)
            .collect();
        let steps = ((dt / SLIDER_STEP).ceil() as u32).clamp(1, MAX_STEPS);
        for id in plates {
            let Some(prop) = self.props.get(&id).filter(|p| p.present()) else {
                continue;
            };
            let (Some(mut slider), Some(bounds)) = (prop.slider, bounds_of(prop.hulls())) else {
                continue;
            };
            let riders = self.lying_on(id);
            let mut mass = prop.mass
                + riders
                    .iter()
                    .filter_map(|r| self.props.get(r))
                    .map(|r| r.mass)
                    .sum::<f32>();
            // What those who come down on it now bring along, kilograms times metres per second.
            let (mut push, mut landed) = (0.0, 0.0);
            for (&id, player) in self.players.iter().filter(|(_, p)| p.alive) {
                let stands =
                    |feet: Vec3| on_top(bounds.min, bounds.max, feet, PLAYER_HULL_RADIUS * 0.5);
                if stands(player.position) {
                    if let Some(&was) = self.plate_feet.get(&id).filter(|&&was| !stands(was)) {
                        let fell = (was.y - player.position.y) / dt;
                        if (0.0..=FASTEST_FALL).contains(&fell) {
                            push += PLAYER_MASS * fell;
                            landed += PLAYER_MASS;
                        }
                    }
                    // T09-855: what is carried weighs under its carrier only.
                    mass += PLAYER_MASS + self.carried_mass(id);
                }
            }
            // T09-298: and the puppets standing on it (a corpse is not counted).
            mass += self
                .puppets
                .values()
                .filter(|p| {
                    p.present() && on_top(bounds.min, bounds.max, p.position, p.hull.radius * 0.5)
                })
                .map(|p| p.mass.unwrap_or(PLAYER_MASS).clamp(1.0, 20_000.0))
                .sum::<f32>();
            let drives: Vec<MotorAxis> = self
                .motors
                .values()
                .filter(|m| m.source == id)
                .map(|m| slider.drive(m.rotation, &m.axes))
                .collect();
            let from = slider.offset;
            // T09-867: a landing passes its speed on, shared out by weight (they go on together: a
            // **stand-in** for the original's contact, which does it over some steps).
            if push > 0.0 {
                slider.speed = (slider.speed * (mass - landed) - push * slider.axis.y) / mass;
            }
            for _ in 0..steps {
                slider.step(mass, self.gravity, &drives, dt / steps as f32);
            }
            let by = slider.axis * (slider.offset - from);
            if let Some(prop) = self.props.get_mut(&id) {
                prop.slider = Some(slider);
            }
            if by == Vec3::ZERO {
                continue;
            }
            for moved in riders.into_iter().chain([id]) {
                if let Some(prop) = self.props.get_mut(&moved) {
                    prop.shift(by);
                }
                self.shift_children(moved, by);
            }
            if by.length() > MOVED {
                self.items_revision += 1;
            }
        }
        let feet = self.players.iter().map(|(&id, p)| (id, p.position));
        self.plate_feet = feet.collect();
    }

    /// The entities parented to the prop `id` (the gong's effect and sound of `3_5_bossarena`) ride
    /// with it when it slides by `by` (T09-259): the prop's own placement is its record, so the model
    /// entity is moved too, and what hangs from it follows.
    fn shift_children(&mut self, id: EntityId, by: Vec3) {
        if self.model.children_of(id).is_ok_and(|c| c.is_empty()) {
            return;
        }
        if let Ok(mut at) = self.model.world_transform(id) {
            at.translation = (Vec3::from(at.translation) + by).to_array();
            let _ = self.model.set_world_transform(id, at);
        }
    }

    /// Every custom detector sees the registered props whose hulls meet it.
    pub(super) fn props_touch_detectors(&mut self) {
        let touched: Vec<(EntityId, EntityId)> = self
            .triggers
            .areas()
            .filter(|(_, area)| area.custom)
            .flat_map(|(id, area)| {
                area.registered
                    .iter()
                    .filter(|e| {
                        self.props.get(e).is_some_and(|p| {
                            // A prop in the player's hands is seen like any other: the big
                            // banana of `1_2` is carried into its secret's detector.
                            p.present()
                                && p.hulls()
                                    .iter()
                                    .any(|h| area.touches_shape(&h.shape(), h.position))
                        })
                    })
                    .map(move |&e| (id, e))
            })
            .collect();
        for (area, prop) in touched {
            self.touch_custom_detection(area, prop);
        }
    }

    /// What the player whose hands are meant ([`Self::set_carrier_slot`]) is carrying.
    #[must_use]
    pub fn carried_prop(&self) -> Option<EntityId> {
        self.carried
    }

    /// The box round the hulls of the prop `id`.
    #[must_use]
    pub(crate) fn prop_box(&self, id: EntityId) -> Option<(Vec3, Vec3)> {
        let b = bounds_of(self.props.get(&id)?.hulls())?;
        Some((b.min, b.max))
    }

    /// Whether the joints that tie the prop `id`, if any, leave it to a hand that takes it: one a
    /// script tied is pulled off (T09-535), and one of the level's own when a script waits for
    /// the prop to be taken, for that script unties it (T09-867: the arm that jams the bridge
    /// switch of `5_1_village`). **Stand-in:** the original takes any prop it is allowed to, tied
    /// or not, and its manipulator then pulls at the joint in vain.
    fn joints_let_go(&self, id: EntityId) -> bool {
        let mut ties = (self.prop_joints.iter())
            .filter(|j| j.ties(id) && !j.pullable)
            .peekable();
        let taken = |(object, event): &(EntityId, String)| *object == id && event == "BeenTaken";
        ties.peek().is_none()
            || ties.all(|j| !j.motor) && self.macros.awaited_events().iter().any(taken)
    }

    /// The nearest prop the player can take that the view from `eye` along `forward` meets, and
    /// how far off it is.
    #[must_use]
    pub fn takeable_prop(&self, eye: Vec3, forward: Vec3, reach: f32) -> Option<(f32, EntityId)> {
        let ray = Ray::new(eye, forward)?;
        self.props
            .values()
            .filter(|p| {
                p.take
                    && !self.usage_enabled(p.entity)
                    && p.present()
                    && !p.carried
                    && !p.held_elsewhere
                    && p.slider.is_none()
                    && p.swing().is_none()
                    && p.braces().is_none()
                    && p.mass > 0.0
                    && self.joints_let_go(p.entity)
            })
            .filter_map(|p| {
                let b = bounds_of(p.hulls())?;
                let inverse = ray.dir.recip();
                let (a, c) = ((b.min - eye) * inverse, (b.max - eye) * inverse);
                let near = a.min(c).max_element().max(0.0);
                let far = a.max(c).min_element();
                (near <= far && near <= reach).then_some((near, p.entity))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Take the prop `id` into the player's hands; its scripts get `BeenTaken`.
    pub fn take_prop(&mut self, id: EntityId) -> bool {
        if self.carried.is_some() {
            return false;
        }
        let Some(prop) = (self.props.get_mut(&id)).filter(|p| p.present() && !p.carried) else {
            return false;
        };
        prop.carried = true;
        prop.loose = None;
        prop.grip = None;
        prop.spin = Vec3::ZERO;
        prop.hand_velocity = Vec3::ZERO;
        prop.tumbling = false;
        let under = bounds_of(prop.hulls());
        self.carried = Some(id);
        self.items_revision += 1;
        // Told before the joint gives way (T09-924): the original's hand has it first and then pulls. The script of the
        // matches of `2_5_land_of_giants` takes one whose joint breaks before for fallen, and burns it up 15 s later.
        self.raise_spawner_event("BeenTaken", id);
        self.raise_spawner_event("ObjectTaken", player_entity_id(self.carrier_slot));
        // The joints a script tied it with give way, each saying `Broken` (T09-535); the prop is
        // in the hands already, so it does not fall.
        self.unlink_joints(|j| !(j.ties(id) && j.pullable));
        // What lay on it falls.
        self.wake_props_on(under.as_slice());
        true
    }

    /// Whether the player who carries, or asks to, stands on the prop `id`: the original takes
    /// nothing from under its own feet and lets go of what it comes to stand on.
    fn carrier_stands_on(&self, id: EntityId) -> bool {
        let player = self.players.get(&player_entity_id(self.carrier_slot));
        let hulls = self.props.get(&id).and_then(|p| bounds_of(p.hulls()));
        player
            .zip(hulls)
            .is_some_and(|(p, b)| on_top(b.min, b.max, p.position, PLAYER_HULL_RADIUS * 0.5))
    }

    /// Take the prop `id` as [`Self::take_prop`] does, taking hold of it where the view from `eye`
    /// along `forward` meets it (T09-298: a heavy prop let go is struck there).
    pub fn take_prop_from(&mut self, id: EntityId, eye: Vec3, forward: Vec3) -> bool {
        let at = self
            .props
            .get(&id)
            .and_then(|p| bounds_of(p.hulls()))
            .and_then(|b| {
                let inverse = forward.recip();
                let (a, c) = ((b.min - eye) * inverse, (b.max - eye) * inverse);
                let near = a.min(c).max_element().max(0.0);
                let far = a.max(c).min_element();
                (near <= far).then(|| {
                    let point = eye + forward * near;
                    (point - b.center()).clamp(-b.half_extents(), b.half_extents())
                })
            });
        let taken = !self.carrier_stands_on(id) && self.take_prop(id);
        if let (true, Some(at), Some(prop)) = (taken, at, self.props.get_mut(&id)) {
            prop.grab = at;
        }
        taken
    }

    /// Let the prop `id`, released in the air by a spawn source, fall with `velocity`.
    pub(super) fn drop_prop(&mut self, id: EntityId, velocity: Vec3) {
        if let Some(prop) = self.props.get_mut(&id) {
            let mut body =
                FreeBody::new(prop.position, false).with_own_collider(ColliderId(id.to_u64()));
            // A body at rest in mid-air would be left there: give it a push downwards.
            body.launch(velocity + Vec3::NEG_Y * 0.1, false);
            prop.loose = Some(body);
            self.items_revision += 1;
        }
    }

    /// Let go of the carried prop, giving it `velocity` on top of what the hands were moving it
    /// with (the original only deletes the joint, and a throw is an impulse); its scripts get
    /// `BeenThrown`.
    pub fn release_prop(&mut self, velocity: Vec3) -> bool {
        let Some(id) = self.carried.take() else {
            return false;
        };
        let limits = self.carry_limits();
        if let Some(prop) = self.props.get_mut(&id) {
            prop.carried = false;
            prop.tumbling = true;
            let mut body =
                FreeBody::new(prop.position, false).with_own_collider(ColliderId(id.to_u64()));
            // A body at rest in mid-air would be left there: give it a push downwards.
            body.launch(velocity + prop.hand_velocity + Vec3::NEG_Y * 0.1, false);
            prop.loose = Some(body);
            prop.spin = off_centre_spin(prop, velocity, limits);
            self.items_revision += 1;
        }
        self.raise_spawner_event("BeenThrown", id);
        self.raise_spawner_event("ObjectThrown", player_entity_id(self.carrier_slot));
        true
    }

    /// Bring the carried prop towards the point `distance` ahead of `eye` along `forward`.
    pub fn carry_prop<S: SpatialQuery + ?Sized>(
        &mut self,
        physics: &S,
        eye: Vec3,
        forward: Vec3,
        distance: f32,
        dt: f32,
    ) {
        let Some(id) = self.carried else { return };
        if self.carrier_stands_on(id) {
            self.release_prop(Vec3::ZERO);
            return;
        }
        let limits = self.carry_limits();
        let gravity = self.gravity;
        let Some((prop, bounds)) = self
            .props
            .get_mut(&id)
            .filter(|p| p.present())
            .and_then(|p| {
                let b = bounds_of(p.hulls())?;
                Some((p, b))
            })
        else {
            // It broke in the player's hands.
            if let Some(p) = self.props.get_mut(&id) {
                p.carried = false;
            }
            self.carried = None;
            self.raise_spawner_event("ObjectThrown", player_entity_id(self.carrier_slot));
            return;
        };
        let room = bounds.half_extents().min_element();
        let dragged = prop.mass * gravity > lift_force(limits);
        let forward = if dragged {
            Vec3::new(forward.x, 0.0, forward.z).normalize_or(forward)
        } else {
            forward
        };
        let distance = Ray::new(eye, forward)
            .and_then(|ray| physics.raycast(&ray, distance + room, &solid_filter()))
            .map_or(distance, |hit| (hit.distance - room).clamp(0.0, distance));
        // A prop the grip cannot carry, or one with "disable centering", hangs from where it was taken hold of;
        // every other is held by its middle (`puppet-carry-rides.md` 1.5).
        let by_grab = prop.by_grip || prop.mass >= limits.max_carrying_mass;
        let held = bounds.center() + if by_grab { prop.grab } else { Vec3::ZERO };
        let mut to = eye + forward * distance - held;
        let mut speed = limits.carry_speed(prop.mass);
        if dragged {
            // Too heavy to lift: it goes along the floor, the slower the heavier, and stays on
            // it (a stand-in for the joint's force limit against the weight and the friction).
            speed *= (lift_force(limits) / (prop.mass * gravity)).clamp(0.25, 1.0);
            to.y = 0.0;
        } else {
            to = round_the_wall(physics, bounds.center(), to, eye);
        }
        let mut by = to.clamp_length_max(speed * dt.max(0.0));
        if dragged {
            by.y = floor_follow(physics, id, &bounds, by, speed * dt.max(0.0));
        }
        prop.hand_velocity = Vec3::ZERO;
        if by.length() > MOVED {
            prop.shift(by);
            if dt > 0.0 {
                prop.hand_velocity = by / dt;
            }
            self.items_revision += 1;
        }
        self.turn_carried(id, forward, dt);
    }

    /// Let the props that have been put down, thrown, hit or pushed fall (after the moving colliders of this
    /// tick are in `physics`). A prop in water is lifted by it (T07-064, [`fluids::lift_in`]), and
    /// each one that touches water for the first time in a quarter of a second throws up a splash:
    /// those of this tick are returned.
    pub fn step_props<S: SpatialQuery + ?Sized>(
        &mut self,
        physics: &S,
        dt: f32,
    ) -> Vec<PropSplash> {
        // T07-068: the hits of the last tick push the props they met.
        self.apply_prop_pushes();
        // T09-154: the props the level has active from its start.
        self.wake_active_props(physics);
        // T09-380: a force field's push and drag on the free props.
        self.apply_force_fields_to_props(dt);
        let mut moved = self.carry_prop_riders(dt);
        let gravity = self.gravity;
        // The water of the level (a few boxes at most; none in most levels).
        let water: Vec<(Fluid, Mat4)> = self
            .fluids()
            .map(|(_, fluid, placement)| (fluid.clone(), placement))
            .collect();
        let mut splashes = Vec::new();
        // T09-299: what flew in this step: where its middle was and how fast it went.
        let mut flew = Vec::new();
        // T09-176: what the player let go, with the velocity it had before this step.
        let mut tumbling = Vec::new();
        for prop in self.props.values_mut() {
            if prop.tumbling
                && !prop.carried
                && let Some(body) = prop.loose
            {
                tumbling.push((prop.entity, body.velocity()));
            }
            let Some(mut body) = prop.loose.filter(|b| b.is_awake() && !prop.carried) else {
                continue;
            };
            let Some(bounds) = bounds_of(prop.hulls()) else {
                continue;
            };
            let radius = bounds.half_extents().min_element();
            flew.push((prop.entity, bounds.center(), body.velocity()));
            let middle = bounds.center() - prop.position;
            let hull = Hull {
                radius,
                bottom: middle.y - bounds.half_extents().y,
                top: middle.y - bounds.half_extents().y + radius * 2.0,
                reach: radius,
            };
            // The ball sits at the bottom of the hulls.
            let centre = Vec3::new(middle.x, (hull.bottom + hull.top) * 0.5, middle.z);
            // What the water is round the prop's box with its origin at `origin`.
            let size = bounds.half_extents() * 2.0;
            let column = |origin: Vec3| {
                let low = origin + Vec3::new(middle.x, middle.y - size.y * 0.5, middle.z);
                fluids::box_in(water.iter().map(|(f, m)| (f, *m)), low, size.y).map(|s| (s, low.y))
            };
            let mut own = prop
                .model_path
                .as_ref()
                .and_then(|p| self.model_surfaces.get(p))
                .copied()
                .unwrap_or_default();
            let axis = prop_body::rolling_axis(prop.hulls());
            if axis.is_none() && prop.is_round() {
                own.friction *= ROLLING;
            }
            let surfaces = self.surfaces.for_body(own).rolling(axis);
            // T09-814: swept as its own hulls.
            let whole = prop_body::parts(prop.hulls(), prop.position);
            let wet = |origin: Vec3| {
                if water.is_empty() {
                    Wet::DRY
                } else {
                    Wet::of(column(origin).map(|(soak, _)| soak), own.density)
                }
            };
            let to = body.step_whole(
                physics,
                &whole,
                &hull,
                centre,
                prop.position,
                gravity,
                false,
                dt,
                surfaces,
                &wet,
            );
            let by = to - prop.position;
            prop.loose = Some(body);
            if by.length() > MOVED {
                prop.shift(by);
                moved = true;
            }
            if !water.is_empty() {
                let touch = column(prop.position);
                if fluids::splash_due(&mut prop.water_idle, touch.is_some(), dt)
                    && !prop.effects_off
                    && let Some((Soak { ratio, .. }, low)) = touch
                {
                    splashes.push(PropSplash {
                        point: Vec3::new(
                            prop.position.x + middle.x,
                            low + size.y * ratio,
                            prop.position.z + middle.z,
                        ),
                        stretch: fluids::splash_stretch(size.length()),
                        ratio,
                    });
                }
            }
        }
        if moved {
            self.items_revision += 1;
        }
        self.note_prop_riders(physics);
        self.meet_with_props(physics, &flew, dt);
        self.bump_props(&flew);
        for (id, before) in tumbling {
            self.tumble_prop(id, before, dt, physics);
        }
        splashes
    }

    /// T09-248: a mover's part carries the loose props lying on it, as the items
    /// ([`FreeBody::carry`]). Whether any moved.
    fn carry_prop_riders(&mut self, dt: f32) -> bool {
        let riders: Vec<(EntityId, Option<(Vec3, Riding)>)> = self
            .props
            .iter()
            .filter_map(|(&id, prop)| Some((id, self.carry_rider(prop.riding?, prop.position))))
            .collect();
        let gravity = self.gravity;
        let mut moved = false;
        for (id, carried) in riders {
            let Some(prop) = self.props.get_mut(&id) else {
                continue;
            };
            prop.riding = None;
            if prop.carried || !prop.present() {
                continue;
            }
            let (Some((to, riding)), Some(mut body)) = (carried, prop.loose) else {
                continue;
            };
            prop.riding = Some(riding);
            let by = body.carry(to - prop.position, gravity, dt);
            prop.loose = Some(body);
            if by.length() > MOVED {
                prop.shift(by);
                moved = true;
            }
        }
        moved
    }

    /// T09-248: which loose props lie on a mover's part now.
    fn note_prop_riders<S: SpatialQuery + ?Sized>(&mut self, physics: &S) {
        if !self.has_mover_parts() {
            return;
        }
        let found: Vec<(EntityId, Option<Riding>)> = self
            .props
            .iter()
            .filter(|(_, prop)| prop.loose.is_some())
            .map(|(&id, prop)| {
                let resting = !prop.carried
                    && prop.present()
                    && prop
                        .loose
                        .is_some_and(|b| b.motion() == Motion::Resting { on_moving: true });
                let foot = resting
                    .then(|| bounds_of(prop.hulls()))
                    .flatten()
                    .map(|b| b.center().with_y(b.min.y));
                let own = Some(ColliderId(id.to_u64()));
                (id, self.riding_at(physics, foot, own, prop.riding))
            })
            .collect();
        for (id, riding) in found {
            if let Some(prop) = self.props.get_mut(&id) {
                if riding.is_none()
                    && let Some(body) = &mut prop.loose
                {
                    body.uncarried();
                }
                prop.riding = riding;
            }
        }
    }

    /// A player lets go of what he holds when he dies.
    pub(super) fn drop_if_dead(&mut self) {
        let dead: Vec<u32> = (self.players.iter())
            .filter(|(_, p)| !p.alive)
            .filter_map(|(&id, _)| player_slot_of(id))
            .collect();
        for slot in dead {
            self.empty_hands(slot);
        }
    }
}

#[cfg(test)]
#[path = "entities_plates_tests.rs"]
mod tests;
