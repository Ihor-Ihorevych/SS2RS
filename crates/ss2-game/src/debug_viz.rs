//! Debug visuals for live shots (roadmap T09-039, split off T09-035): a small cross per live
//! [`ProjectileWorld`] projectile, depth-tested, and a short-lived cross per hitscan/explosion
//! impact point, always on top — both through [`DebugDraw`]'s [`DebugCategory::Gameplay`] overlay
//! (`r_debug gameplay`), following [`crate::physics_debug`]'s own pattern (T07-016). Nothing is
//! drawn unless that overlay is on.
//!
//! [`ImpactMarks`] is the only stateful piece here, and it is sim-safe like the rest of this
//! crate: it keeps no wall clock, only each mark's own age in sim seconds, aged by the caller's
//! own `dt` ([`ImpactMarks::advance`]), and drops a mark once it has faded for
//! [`IMPACT_MARK_LIFETIME`] sim seconds — the task's own "about 1 s", not a decompiled constant.
//! Live projectiles need no such state: [`draw_projectiles`] reads [`ProjectileWorld`]'s current
//! positions fresh every call.
//!
//! `crate::play::PlaySession` owns one [`ImpactMarks`] for its whole level (`impact_marks`),
//! recording a mark for every hitscan pellet `PlaySession::fire_weapon_shot` fires and every
//! [`crate::projectile::Explosion`] `PlaySession::update`'s own [`ProjectileWorld::step`]
//! produces; the caller draws both it and the live projectiles into its own per-frame
//! [`DebugDraw`] and hands [`DebugDraw::lines`] to the renderer
//! (`ss2_render::Renderer::set_debug_lines`, `docs/DEBUG_DRAW.md`). Leaving the level drops the
//! whole session, marks included — there is no explicit clear beyond that.

use ss2_core::math::Vec3;
use ss2_render_api::{Aabb, DebugCategory, DebugColor, DebugDraw};

use crate::hull::Hull;
use crate::projectile::ProjectileWorld;

const CATEGORY: DebugCategory = DebugCategory::Gameplay;

/// How long an impact mark is kept, in sim seconds (module docs: the task's own "about 1 s").
pub const IMPACT_MARK_LIFETIME: f32 = 1.0;

/// Half the length of a live-projectile marker cross's arms, metres.
const PROJECTILE_MARKER_HALF: f32 = 0.15;

/// Half the length of a fresh impact mark's arms, metres (shrinks as it fades, see
/// [`ImpactMarks::draw`]).
const IMPACT_MARK_HALF: f32 = 0.3;

/// A small axis-aligned cross centred on `center`, `half` long on each of its six arms,
/// depth-tested or always on top per `on_top`.
fn draw_cross(debug: &mut DebugDraw, center: Vec3, half: f32, color: DebugColor, on_top: bool) {
    for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
        let offset = axis * half;
        if on_top {
            debug.line_on_top(CATEGORY, center - offset, center + offset, color);
        } else {
            debug.line(CATEGORY, center - offset, center + offset, color);
        }
    }
}

/// A small depth-tested cross at every still-flying projectile's current position
/// ([`ProjectileWorld::positions`]); nothing is recorded for an empty world, or at all while the
/// `gameplay` overlay is off (module docs).
pub fn draw_projectiles(debug: &mut DebugDraw, projectiles: &ProjectileWorld, color: DebugColor) {
    for position in projectiles.positions() {
        draw_cross(debug, position, PROJECTILE_MARKER_HALF, color, false);
    }
}

/// A debug box round the hull of every spawned puppet, at its stretch, for whichever puppet
/// `has_model` is `false` for: `ss2-app` (T09-040) resolves and draws a real model for a puppet whose own `.ep`
/// file (`crate::entities::PuppetRuntime::params_path`) names one it can load, and passes `true`
/// for exactly those; this box is the fallback for the rest (no path at all, or a model this
/// crate could not resolve or upload) — never both for the same puppet.
pub fn draw_puppets(
    debug: &mut DebugDraw,
    puppets: impl Iterator<Item = (Vec3, Hull, bool)>,
    color: DebugColor,
) {
    for (position, hull, has_model) in puppets {
        if !has_model {
            let low = position + Vec3::new(-hull.radius, hull.bottom, -hull.radius);
            let high = position + Vec3::new(hull.radius, hull.top, hull.radius);
            debug.aabb(CATEGORY, Aabb::new(low, high), color);
        }
    }
}

/// Half the size of an item pickup's debug box, metres (T09-016: smaller than a puppet's own —
/// a pickup model is a hand-held-sized prop, not a character).
const ITEM_BOX_HALF: f32 = 0.3;

/// A debug box at every still-in-the-world item pickup's own position, for whichever item
/// `has_model` is `false` for (T09-016, updated T09-061 to match [`draw_puppets`]'s own split):
/// `ss2-app` (T09-061) resolves and draws a real model for an item whose own record names one it
/// can load, and passes `true` for exactly those; this box is the fallback for the rest (no path
/// at all, or a model this crate could not resolve or upload) — never both for the same item.
pub fn draw_items(
    debug: &mut DebugDraw,
    items: impl Iterator<Item = (Vec3, bool)>,
    color: DebugColor,
) {
    let half = Vec3::splat(ITEM_BOX_HALF);
    for (position, has_model) in items {
        if !has_model {
            debug.aabb(CATEGORY, Aabb::new(position - half, position + half), color);
        }
    }
}

/// Half the size of a door's debug box, metres (T07-055: a doorway-sized stand-in, matching
/// `crate::entities`'s own generic collider slab before a real model's bounds replace it).
const DOOR_BOX_HALF: Vec3 = Vec3::new(1.0, 1.1, 0.15);

/// A debug box at every spawned door's own position, for whichever door `has_model` is `false`
/// for (T07-055, same split as [`draw_puppets`]/[`draw_items`]): `ss2-app`'s own `door_render`
/// resolves and draws a real model for a door whose own `ep_pmcModel` names one it can load, and
/// passes `true` for exactly those; this box is the fallback for the rest — never both for the
/// same door, and never load-bearing (`GameplayWorld::set_door_model_resolved`, not this draw,
/// decides whether a door collides).
pub fn draw_doors(
    debug: &mut DebugDraw,
    doors: impl Iterator<Item = (Vec3, bool)>,
    color: DebugColor,
) {
    for (position, has_model) in doors {
        if !has_model {
            debug.aabb(
                CATEGORY,
                Aabb::new(position - DOOR_BOX_HALF, position + DOOR_BOX_HALF),
                color,
            );
        }
    }
}

/// Half the size of a mover's debug box, metres (T07-057: the model-less `CAnimatedMoverEntity`
/// has no bind-pose bounds to read at all, module docs on [`crate::mechanisms`] — unlike a door's
/// own box this one is never load-bearing and never collides, only a visible stand-in for its own
/// sampled placement).
const MOVER_BOX_HALF: Vec3 = Vec3::new(0.5, 0.1, 0.5);

/// A debug box at every spawned mover's own **live** world position (T07-057,
/// `GameplayWorld::mover_position`, resampled every tick by `GameplayWorld::think_mechanisms`) —
/// the model-less mover has no real mesh of its own to draw (module docs), so this is the only
/// way its own motion (a lift, a moving platform) is visible without a model that parents to it.
/// On the entities' overlay ([`DebugCategory::Misc`]), which is off until somebody asks for it.
pub fn draw_movers(
    debug: &mut DebugDraw,
    positions: impl Iterator<Item = Vec3>,
    color: DebugColor,
) {
    for position in positions {
        debug.aabb(
            DebugCategory::Misc,
            Aabb::new(position - MOVER_BOX_HALF, position + MOVER_BOX_HALF),
            color,
        );
    }
}

/// One fading mark at an impact point (module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
struct ImpactMark {
    position: Vec3,
    age: f32,
}

/// Every still-fading hitscan/explosion impact mark of one level (module docs).
///
/// ```
/// use ss2_core::math::Vec3;
/// use ss2_game::debug_viz::{IMPACT_MARK_LIFETIME, ImpactMarks};
///
/// let mut marks = ImpactMarks::new();
/// marks.record(Vec3::ZERO);
/// assert_eq!(marks.len(), 1);
/// marks.advance(IMPACT_MARK_LIFETIME * 0.5);
/// assert_eq!(marks.len(), 1, "not yet expired");
/// marks.advance(IMPACT_MARK_LIFETIME * 0.5);
/// assert_eq!(marks.len(), 0, "about 1 s of sim time later, it is gone");
/// ```
#[derive(Clone, Debug, Default)]
pub struct ImpactMarks {
    marks: Vec<ImpactMark>,
}

impl ImpactMarks {
    /// An empty set of marks.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a fresh mark (age 0) at `position`. A non-finite position is dropped, not
    /// recorded — like [`DebugDraw`] itself does for bad input.
    pub fn record(&mut self, position: Vec3) {
        if position.is_finite() {
            self.marks.push(ImpactMark { position, age: 0.0 });
        }
    }

    /// Age every mark by `dt` sim seconds and drop those that have reached
    /// [`IMPACT_MARK_LIFETIME`]. A non-finite or negative `dt` is ignored (module docs: no wall
    /// clock here, only the caller's own sim step).
    pub fn advance(&mut self, dt: f32) {
        if !dt.is_finite() || dt < 0.0 {
            return;
        }
        for mark in &mut self.marks {
            mark.age += dt;
        }
        self.marks.retain(|mark| mark.age < IMPACT_MARK_LIFETIME);
    }

    /// Drop every mark at once (leaving the level).
    pub fn clear(&mut self) {
        self.marks.clear();
    }

    /// How many marks are still fading.
    #[must_use]
    pub fn len(&self) -> usize {
        self.marks.len()
    }

    /// Whether no mark is still fading.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    /// Draw every still-fading mark as an always-on-top cross (module docs), shrinking and
    /// dimming linearly from `color` towards nothing as its age approaches
    /// [`IMPACT_MARK_LIFETIME`].
    pub fn draw(&self, debug: &mut DebugDraw, color: DebugColor) {
        for mark in &self.marks {
            let life = (1.0 - mark.age / IMPACT_MARK_LIFETIME).clamp(0.0, 1.0);
            let faded = DebugColor([
                (f32::from(color.0[0]) * life) as u8,
                (f32::from(color.0[1]) * life) as u8,
                (f32::from(color.0[2]) * life) as u8,
                color.0[3],
            ]);
            draw_cross(
                debug,
                mark.position,
                IMPACT_MARK_HALF * life.max(0.2),
                faded,
                true,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projectile::{DamageType, Pair, ProjectileClass, ProjectileSpawn, TargetId};

    fn on() -> DebugDraw {
        let mut d = DebugDraw::new(10_000, 16);
        d.overlays_mut().set(DebugCategory::Gameplay, true);
        d
    }

    fn toy_class() -> ProjectileClass {
        ProjectileClass {
            push: None,
            shot_down: Default::default(),
            piercing: Default::default(),
            body: crate::free_body::Surface::DEFAULT,
            source: crate::combat_fx::ProjectileSource::NONE,
            falls_under_gravity: false,
            mass: 0.0,
            homing: false,
            add_shooter_velocity: false,
            horizontal_launch: false,
            flying_speed: 10.0,
            life_time: 100.0,
            ignore_launcher_period: 0.0,
            dont_explode_period: 0.0,
            explodes_on_first_touch: true,
            explodes_on_puppets: true,
            direct_damage: Pair::flat(10.0),
            area_damage: Pair::flat(0.0),
            damage_hotspot: Pair::flat(0.0),
            damage_falloff: Pair::flat(0.0),
            damage_type: DamageType::from_raw(0),
            range_damage_owner_multiplier: 1.0,
            direct_damage_owner_multiplier: 1.0,
            stop_seeking_distance: 0.0,
            seeking_angular_velocity_deg: 0.0,
            min_power_seeking_ratio: 0.0,
            seek: crate::projectile::SeekParams::default(),
        }
    }

    #[test]
    fn nothing_is_drawn_unless_the_gameplay_overlay_is_on() {
        let mut off = DebugDraw::new(10_000, 16);
        let mut world = ProjectileWorld::new();
        world.spawn(ProjectileSpawn {
            class: toy_class(),
            position: Vec3::ZERO,
            direction: Vec3::NEG_Z,
            launch_velocity: None,
            shooter_velocity: Vec3::ZERO,
            fire_power: 0.0,
            owner: TargetId(0),
            damage_multiplier: 1.0,
            homing_target: None,
            max_bounces: 0,
        });
        draw_projectiles(&mut off, &world, DebugColor::YELLOW);
        assert_eq!(off.line_count(), 0);
        let mut marks = ImpactMarks::new();
        marks.record(Vec3::ONE);
        marks.draw(&mut off, DebugColor::RED);
        assert_eq!(off.line_count(), 0);
    }

    #[test]
    fn a_live_projectile_draws_one_cross_at_its_own_position() {
        let mut d = on();
        let mut world = ProjectileWorld::new();
        world.spawn(ProjectileSpawn {
            class: toy_class(),
            position: Vec3::new(1.0, 2.0, 3.0),
            direction: Vec3::NEG_Z,
            launch_velocity: None,
            shooter_velocity: Vec3::ZERO,
            fire_power: 0.0,
            owner: TargetId(0),
            damage_multiplier: 1.0,
            homing_target: None,
            max_bounces: 0,
        });
        draw_projectiles(&mut d, &world, DebugColor::YELLOW);
        assert_eq!(d.line_count(), 3, "one line per axis");
        for line in d.lines() {
            assert!(line.depth_test, "a live projectile marker is depth-tested");
            let mid = (line.from + line.to) * 0.5;
            assert!((mid - Vec3::new(1.0, 2.0, 3.0)).length() < 1e-5);
        }
        let mut empty = on();
        draw_projectiles(&mut empty, &ProjectileWorld::new(), DebugColor::YELLOW);
        assert_eq!(empty.line_count(), 0, "nothing flying, nothing drawn");
    }

    #[test]
    fn an_impact_mark_is_always_on_top_and_fades_with_age() {
        let mut marks = ImpactMarks::new();
        marks.record(Vec3::new(5.0, 0.0, 0.0));
        let mut fresh = on();
        marks.draw(&mut fresh, DebugColor::RED);
        assert_eq!(fresh.line_count(), 3);
        assert!(
            fresh.lines().iter().all(|l| !l.depth_test),
            "an impact mark must stay visible however it is occluded"
        );
        assert_eq!(
            fresh.lines()[0].color,
            DebugColor::RED,
            "fresh: full colour"
        );

        marks.advance(IMPACT_MARK_LIFETIME * 0.5);
        let mut half = on();
        marks.draw(&mut half, DebugColor::RED);
        let faded = half.lines()[0].color.0[0];
        assert!(
            faded < 255 && faded > 0,
            "half-way through its life it is dimmer but not gone: {faded}"
        );
    }

    #[test]
    fn an_impact_mark_expires_after_about_one_second_of_sim_time() {
        let mut marks = ImpactMarks::new();
        marks.record(Vec3::ZERO);
        marks.record(Vec3::X);
        assert_eq!(marks.len(), 2);
        marks.advance(0.5);
        assert_eq!(marks.len(), 2, "not yet expired at half the lifetime");
        marks.advance(0.5 - 1e-3);
        assert_eq!(marks.len(), 2, "still alive just short of the lifetime");
        marks.advance(2e-3);
        assert!(marks.is_empty(), "both expired once past the lifetime");
    }

    #[test]
    fn advance_ignores_bad_dt_and_record_ignores_bad_position() {
        let mut marks = ImpactMarks::new();
        marks.record(Vec3::new(f32::NAN, 0.0, 0.0));
        assert!(marks.is_empty(), "a non-finite position is dropped");
        marks.record(Vec3::ZERO);
        marks.advance(-1.0);
        marks.advance(f32::NAN);
        assert_eq!(marks.len(), 1, "a non-finite/negative dt is ignored");
    }

    #[test]
    fn clearing_drops_every_mark_at_once() {
        let mut marks = ImpactMarks::new();
        marks.record(Vec3::ZERO);
        marks.record(Vec3::X);
        marks.clear();
        assert!(marks.is_empty());
    }

    #[test]
    fn a_puppet_without_a_model_draws_a_box_one_with_a_model_draws_nothing() {
        let mut d = on();
        draw_puppets(
            &mut d,
            [
                (Vec3::new(1.0, 2.0, 3.0), Hull::STAND_IN, false),
                (Vec3::ZERO, Hull::STAND_IN, true),
            ]
            .into_iter(),
            DebugColor::GREEN,
        );
        // `aabb` draws 12 edges; the puppet with a model (drawn by `ss2-app` instead, module
        // docs) contributes none to this debug-only draw list.
        assert_eq!(d.line_count(), 12);
        let mut off = DebugDraw::new(10_000, 16);
        draw_puppets(
            &mut off,
            [(Vec3::ZERO, Hull::STAND_IN, false)].into_iter(),
            DebugColor::GREEN,
        );
        assert_eq!(
            off.line_count(),
            0,
            "nothing drawn while the overlay is off"
        );
    }

    #[test]
    fn an_item_with_no_model_draws_a_box_one_with_a_model_does_not() {
        let mut d = on();
        draw_items(
            &mut d,
            [(Vec3::new(1.0, 0.0, 0.0), false), (Vec3::ZERO, true)].into_iter(),
            DebugColor::YELLOW,
        );
        // `ss2-app` draws the second item's own model instead (module docs); only the first
        // contributes to this debug-only draw list.
        assert_eq!(d.line_count(), 12, "one item with no model, 12 edges");

        let mut off = DebugDraw::new(10_000, 16);
        draw_items(
            &mut off,
            [(Vec3::ZERO, false)].into_iter(),
            DebugColor::YELLOW,
        );
        assert_eq!(
            off.line_count(),
            0,
            "nothing drawn while the overlay is off"
        );
    }
}
