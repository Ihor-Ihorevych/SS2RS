use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_format_cb::{Band as CbBand, Mover, VelocityAdjuster};
use ss2_format_ep::{ParamMember, ParamObject};
use ss2_physics::query::QueryWorld;
use ss2_sim::{EntityId, Record, RecordValue, Transform};
use ss2_vfs::Vfs;

use super::*;
use crate::ai::AiProfile;
use crate::behavior::CompiledBehavior;
use crate::behavior::tests::{band, mover, sample_behavior, state};
use crate::brain::PuppetBrain;
use crate::difficulty::{CoopScaling, Difficulty, DifficultyTable, Effective};
use crate::enemy_attacks::{AttackTables, EnemyAttackProfile, MeleeAttack};
use crate::entities::GameplayWorld;

pub(crate) fn env(speed: (f32, f32)) -> Environment {
    Environment {
        acceleration: 40.0,
        deceleration: 40.0,
        speed: Range {
            min: speed.0,
            max: speed.1,
        },
        moving_rotation: Range {
            min: 360.0,
            max: 360.0,
        },
        standing_rotation: Range {
            min: 180.0,
            max: 180.0,
        },
        slow_limit: 2.5,
    }
}

pub(crate) fn walker() -> Motion {
    Motion {
        model: Model::Legged,
        environments: [
            Some(env((6.0, 8.0))),
            Some(env((9.0, 9.0))),
            Some(env((3.0, 3.0))),
        ],
        abilities: MA_WALK | MA_CAN_STRAFE_H,
        allowed_angle: 45.0,
        same_velocity_all_difficulties: false,
        look_cone: 90.0,
        step_up: 2.0,
        step_down: 8.0,
        fall_height: 2.5,
        jump_speed: 10.0,
        jump_slope: 60.0,
        patrol_thrust: None,
        pass_speed: 0.0,
        steer_radius: 0.0,
        steer_limit: None,
        turn_ease: 0.0,
    }
}

#[test]
fn the_medium_is_the_pose_s_answer_not_the_state_s_band_lists() {
    let m = walker();
    assert_eq!(m.medium(MA_WALK), Medium::Land);
    assert_eq!(m.medium(MA_WALK | MA_CAN_STRAFE_H), Medium::Land);
    assert_eq!(m.medium(MA_WALK | MA_FLY), Medium::Air, "the fly pose");
    assert_eq!(m.medium(MA_FLY), Medium::Air);
    // Swimming needs a fluid contact (`FluidContact`): none here.
    assert_eq!(m.medium(MA_SWIM), Medium::Land);
    // An aircraft is always in the air, whatever its abilities.
    let aircraft = Motion {
        model: Model::Aircraft,
        environments: [None, Some(env((30.0, 30.0))), None],
        ..m
    };
    assert_eq!(aircraft.medium(0), Medium::Air);
    assert_eq!(aircraft.medium(MA_WALK), Medium::Air);
}

fn wet(ratio: f32, density: f32) -> FluidContact {
    FluidContact {
        ratio,
        density,
        ..FluidContact::default()
    }
}

#[test]
fn a_puppet_that_may_swim_is_in_the_water_medium_by_how_deep_it_is_in_thick_enough_water() {
    let m = walker();
    let swimmer = MA_WALK | MA_SWIM;
    assert_eq!(m.medium_in(swimmer, wet(0.4, 1000.0)), Medium::Land);
    assert_eq!(
        m.medium_in(swimmer, wet(0.5, 1000.0)),
        Medium::Land,
        "more than half"
    );
    assert_eq!(m.medium_in(swimmer, wet(0.51, 1000.0)), Medium::Water);
    assert_eq!(
        m.water_pose(swimmer, wet(0.51, 1000.0)),
        Some(WaterPose::Swim)
    );
    assert_eq!(
        m.water_pose(swimmer, wet(0.99, 1000.0)),
        Some(WaterPose::Swim)
    );
    assert_eq!(
        m.water_pose(swimmer, wet(0.995, 1000.0)),
        Some(WaterPose::Dive)
    );
    // Thin fluid carries nobody.
    assert_eq!(m.medium_in(swimmer, wet(1.0, 500.0)), Medium::Land);
    // Without the ability a puppet wades on, and a flier keeps the air.
    assert_eq!(m.medium_in(MA_WALK, wet(1.0, 1000.0)), Medium::Land);
    assert_eq!(m.medium_in(swimmer | MA_FLY, wet(1.0, 1000.0)), Medium::Air);
    // Its water record is the third one.
    assert_eq!(m.nominal_speed(Medium::Water, 0.0), Some(3.0));
}

#[test]
fn a_swimmer_standing_in_the_river_swims_and_one_on_the_bank_does_not() {
    let swimmer = Motion {
        abilities: MA_WALK | MA_SWIM,
        ..walker()
    };
    let (mut w, id) = world_with(vec![], vec![], 1, Some(swimmer));
    w.insert_fluid(
        ss2_sim::EntityId::new(9_000, 0),
        crate::fluids::Fluid {
            min: Vec3::new(-100.0, -5.0, -100.0),
            max: Vec3::new(100.0, 4.0, 100.0),
            density: 1000.0,
            damping: 0.85,
        },
    );
    assert_eq!(
        w.puppet(id).unwrap().medium(),
        Medium::Land,
        "not measured yet"
    );
    w.step_fluid_contacts();
    let p = w.puppet(id).unwrap();
    assert_eq!(p.medium(), Medium::Water);
    assert!(p.fluid.ratio > 0.99, "{}", p.fluid.ratio);
    assert_eq!(p.water_pose(), Some(WaterPose::Dive));
    // Out of the water again (lifted onto the bank).
    w.puppet_mut(id).unwrap().position.y = 20.0;
    w.step_fluid_contacts();
    assert_eq!(w.puppet(id).unwrap().medium(), Medium::Land);
    // One that may not swim is never measured.
    let (mut w, id) = world_with(vec![], vec![], 1, Some(walker()));
    w.insert_fluid(
        ss2_sim::EntityId::new(9_000, 0),
        crate::fluids::Fluid {
            min: Vec3::new(-100.0, -5.0, -100.0),
            max: Vec3::new(100.0, 4.0, 100.0),
            density: 1000.0,
            damping: 0.85,
        },
    );
    w.step_fluid_contacts();
    assert_eq!(w.puppet(id).unwrap().medium(), Medium::Land);
    assert_eq!(w.puppet(id).unwrap().fluid, FluidContact::default());
}

#[test]
fn the_nominal_speed_is_the_record_of_the_medium_blended_by_the_puppet_s_random_number() {
    let m = walker();
    assert_eq!(m.nominal_speed(Medium::Land, 0.0), Some(6.0));
    assert_eq!(m.nominal_speed(Medium::Land, 0.25), Some(6.5));
    assert_eq!(m.nominal_speed(Medium::Land, 1.0), Some(8.0));
    assert_eq!(m.nominal_speed(Medium::Air, 0.7), Some(9.0));
    assert_eq!(m.nominal_speed(Medium::Water, 0.7), Some(3.0));
    let aircraft = Motion {
        model: Model::Aircraft,
        environments: [None, Some(env((30.0, 30.0))), None],
        ..m
    };
    assert_eq!(aircraft.nominal_speed(Medium::Land, 0.5), None);
}

#[test]
fn the_band_and_the_puppet_multipliers_are_separate_factors_of_one_product() {
    let ava = VelocityAdjuster {
        speed: 1.25,
        ..VelocityAdjuster::default()
    };
    assert_eq!(band_speed_multiplier(&ava, 1.0), 1.25);
    assert_eq!(band_speed_multiplier(&ava, 0.8), 1.25 * 0.8);
    assert_eq!(
        band_speed_multiplier(&VelocityAdjuster::default(), 1.0),
        1.0
    );
    // The difficulty's enemy speed applies to an evil behaviour whose record does not opt out.
    let m = walker();
    assert_eq!(puppet_speed_multiplier(Some(&m), true, 1.25), 1.25);
    assert_eq!(puppet_speed_multiplier(Some(&m), false, 1.25), 1.0);
    assert_eq!(puppet_speed_multiplier(None, true, 0.75), 0.75);
    let same = Motion {
        same_velocity_all_difficulties: true,
        ..m
    };
    assert_eq!(puppet_speed_multiplier(Some(&same), true, 1.25), 1.0);
}

// ---- reading a parameter file ---------------------------------------------------------------------

fn member(owner: &str, name: &str, value: ParamValue) -> ParamMember {
    ParamMember {
        owner: owner.into(),
        name: name.into(),
        value,
    }
}

fn env_object(speed: (f64, f64), moving: f64, standing: f64) -> ParamValue {
    let e = |n: &str, v: f64| member("SPuppetEnvironmentParams", n, ParamValue::Float(v));
    ParamValue::Object(Box::new(ParamObject {
        class: "SPuppetEnvironmentParams".into(),
        members: vec![
            e("1", 200.0),
            e("2", 40.0),
            e("3", speed.0),
            e("4", speed.1),
            e("7", 2.5),
            e("5", moving),
            e("6", moving),
            e("pep_fStandingRotationMin", standing),
            e("pep_fStandingRotationMax", standing),
        ],
    }))
}

fn moving_abilities(abilities: u32, angle: f64, same: i64) -> ParamValue {
    ParamValue::Object(Box::new(ParamObject {
        class: "SMovingAbilities".into(),
        members: vec![
            member(
                "SMovingAbilities",
                "ma_maMovingAbilities",
                ParamValue::Enum {
                    type_name: "MoveAbilities".into(),
                    value: abilities,
                },
            ),
            member(
                "SMovingAbilities",
                "ma_fAllowedHorAngleForMovingForward",
                ParamValue::Float(angle),
            ),
            member(
                "SMovingAbilities",
                "ma_bSameVelocityAllDifficulties",
                ParamValue::Int(same),
            ),
        ],
    }))
}

fn params(class: &str, members: Vec<ParamMember>) -> EntityParams {
    EntityParams {
        class_chain: vec![class.into(), "SPuppetParams".into()],
        root: ParamObject {
            class: class.into(),
            members,
        },
    }
}

#[test]
fn a_legged_record_gives_three_environments_in_the_order_the_file_stores_them() {
    let p = params(
        "SLeggedPuppetParams",
        vec![
            member("SPuppetParams", "7", moving_abilities(0x43, 20.0, 1)),
            member(
                "SLeggedPuppetParams",
                "1",
                env_object((12.0, 12.0), 360.0, 180.0),
            ),
            member(
                "SLeggedPuppetParams",
                "2",
                env_object((120.0, 120.0), 90.0, 90.0),
            ),
            member(
                "SLeggedPuppetParams",
                "3",
                env_object((6.0, 6.0), 360.0, 180.0),
            ),
        ],
    );
    let m = Motion::from_params(&p).expect("a legged record");
    assert_eq!(m.model, Model::Legged);
    assert_eq!(m.abilities, 0x43);
    assert_eq!(m.allowed_angle, 20.0);
    assert!(m.same_velocity_all_difficulties);
    assert_eq!(m.nominal_speed(Medium::Land, 0.5), Some(12.0));
    assert_eq!(m.nominal_speed(Medium::Air, 0.5), Some(120.0));
    let air = m.environment(Medium::Air).unwrap();
    assert_eq!(air.moving_rotation.blend(0.5), 90.0);
    assert_eq!(air.standing_rotation.min, 90.0);
    assert_eq!((air.acceleration, air.deceleration), (200.0, 40.0));
    assert_eq!(m.medium(m.abilities), Medium::Air);
}

#[test]
fn an_aircraft_record_has_one_flight_record_and_a_turret_has_none() {
    let p = params(
        "SAircraftPuppetParams",
        vec![
            member("SPuppetParams", "7", moving_abilities(0x3a, 180.0, 0)),
            member(
                "SAircraftPuppetParams",
                "app_fMaxFrontVel",
                ParamValue::Float(40.0),
            ),
            member(
                "SAircraftPuppetParams",
                "app_fAngVelH",
                ParamValue::Float(90.0),
            ),
        ],
    );
    let m = Motion::from_params(&p).expect("an aircraft record");
    assert_eq!(m.model, Model::Aircraft);
    assert_eq!(m.nominal_speed(Medium::Air, 0.3), Some(40.0));
    assert_eq!(
        m.environment(Medium::Air).unwrap().moving_rotation.min,
        90.0
    );
    assert!(m.environment(Medium::Land).is_none());
    assert!(Motion::from_params(&params("STurretPuppetParams", vec![])).is_none());
}

/// T09-858: the enemy hover craft (`Levitator`) has a movement record of its own: it was none, so
/// it never turned to its foe. The numbers are those of its file.
fn levitator_params(with_heading_motor: bool) -> EntityParams {
    let float = |n: &str, v: f64| member("SHovercraftPuppetParams", n, ParamValue::Float(v));
    let mut abilities = moving_abilities(MA_WALK | MA_CAN_STRAFE_H, 180.0, 0);
    if let ParamValue::Object(o) = &mut abilities {
        o.members.push(member(
            "SMovingAbilities",
            "ma_fHorAngleForMaxSteering",
            ParamValue::Float(45.0),
        ));
    }
    let mut members = vec![
        member("SPuppetParams", "7", abilities),
        float("hpp_fFrontAcceleration", 10.0),
        float("hpp_fFrontDecceleration", 20.0),
        float("hpp_fMaxVelForward", 9.0),
    ];
    if with_heading_motor {
        members.push(float("hpp_fMaxHVelocity", 150.0));
    }
    params("SHovercraftPuppetParams", members)
}

#[test]
fn a_hover_craft_that_steers_itself_moves_and_turns_by_its_hover_members() {
    let m = Motion::from_params(&levitator_params(true)).expect("a hover craft record");
    assert_eq!(m.medium(m.abilities), Medium::Land);
    assert_eq!(m.nominal_speed(Medium::Land, 0.5), Some(9.0));
    let land = m.environment(Medium::Land).unwrap();
    assert_eq!((land.acceleration, land.deceleration), (10.0, 20.0));
    assert_eq!(land.moving_rotation.blend(0.5), 150.0);
    assert_eq!(land.standing_rotation.blend(0.5), 150.0);
    // The turn falls with the angle left below the 45 degrees of its file.
    assert!((m.turn_ease - 45.0_f32.to_radians()).abs() < 1.0e-6);
    // Without its heading motor the record is not one.
    assert!(Motion::from_params(&levitator_params(false)).is_none());
}

/// T09-858: such a craft comes round to its foe at its heading motor's rate, slowing as the angle
/// left falls under the 45 degrees of its file (it used to keep the way it was placed).
#[test]
fn a_hover_craft_comes_round_to_its_foe_at_the_heading_motor_s_rate() {
    let motion = Motion::from_params(&levitator_params(true)).unwrap();
    let far = cb_band("Far", 500.0, 1.0, 1.0);
    let (mut w, id) = world_with(vec![far], vec![], 1, Some(motion));
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    // The foe is 90 degrees to the side of where it looks (it looks along -Z).
    let foe = [Vec3::new(90.0, 0.0, 0.0)];
    w.wait_out_reaction_delay(&physics, &foe, &profile);
    let heading = |w: &GameplayWorld| {
        crate::facing::heading_of(crate::entities::puppet_forward(w.puppet(id).unwrap()))
    };
    let mut turned_at = Vec::new();
    for _ in 0..120 {
        w.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
        turned_at.push(heading(&w).abs());
    }
    // At no step faster than 150 degrees a second.
    let fastest = turned_at
        .windows(2)
        .map(|p| (p[1] - p[0]).abs())
        .fold(0.0_f32, f32::max);
    assert!(fastest > 0.5_f32.to_radians(), "it turns: {fastest}");
    assert!(
        fastest <= 150.0_f32.to_radians() / 60.0 + 1.0e-4,
        "{fastest}"
    );
    // And is round after two seconds.
    let last = *turned_at.last().unwrap();
    assert!((last - std::f32::consts::FRAC_PI_2).abs() < 0.05, "{last}");
}

// ---- the movement step in `think_ai` --------------------------------------------------------------

pub(crate) fn cb_band(name: &str, distance: f32, speed: f32, mover_speed: f32) -> CbBand {
    let mut m: Mover = mover(ss2_format_cb::MoverKind::TowardsFoe);
    m.speed_multiplier = mover_speed;
    CbBand {
        velocity: VelocityAdjuster {
            speed,
            ..VelocityAdjuster::default()
        },
        ..band(name, distance, Some(m), 3.0, Default::default())
    }
}

fn puppet_record(id: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

/// A puppet at the origin with a one-state behaviour: `land` and `air` band lists, `alignment`
/// as the behaviour's own, the given movement record, a 4 m/s profile speed.
pub(crate) fn world_with(
    land: Vec<CbBand>,
    air: Vec<CbBand>,
    alignment: u32,
    motion: Option<Motion>,
) -> (GameplayWorld, EntityId) {
    let mut cb = sample_behavior();
    cb.alignment = alignment;
    let mut only = state("Default", land);
    only.air = air;
    cb.states = vec![only];
    let brain = PuppetBrain {
        def: Arc::new(CompiledBehavior::compile(&cb).unwrap()),
        attacks: AttackTables::default(),
    };
    let mut world = GameplayWorld::new();
    let id = world.spawn_records(&[puppet_record(7)]).entities[0]
        .1
        .unwrap();
    let puppet = world.puppet_mut(id).unwrap();
    puppet.attack = Some(EnemyAttackProfile {
        chase_speed: 4.0,
        melee: Some(MeleeAttack {
            range: 3.0,
            damage: 15.0,
        }),
        shoot: None,
        knockout: None,
    });
    puppet.brain = Some(brain);
    puppet.motion = motion;
    (world, id)
}

/// How far (metres along +x) the puppet walks in `seconds` towards a foe 90 m away.
pub(crate) fn walked(world: &mut GameplayWorld, id: EntityId, seconds: f32) -> f32 {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let foe = [Vec3::new(90.0, 0.0, 0.0)];
    // It takes the foe after its reaction delay (T09-096), which is not walked time.
    world.wait_out_reaction_delay(&physics, &foe, &profile);
    for _ in 0..(seconds * 60.0) as usize {
        world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
    }
    world.puppet(id).unwrap().position.x
}

#[test]
fn the_band_s_velocity_adjuster_and_the_mover_multiply_the_walking_speed() {
    // 4 m/s x 0.5 (adjuster) x 1.5 (mover) = 3 m/s.
    let (mut w, id) = world_with(vec![cb_band("Far", 500.0, 0.5, 1.5)], vec![], 1, None);
    let x = walked(&mut w, id, 2.0);
    assert!((x - 6.0).abs() < 0.2, "{x}");
    // No multipliers: 4 m/s.
    let (mut w, id) = world_with(vec![cb_band("Far", 500.0, 1.0, 1.0)], vec![], 1, None);
    let x = walked(&mut w, id, 2.0);
    assert!((x - 8.0).abs() < 0.2, "{x}");
}

/// T09-208: a flier that is not a boss builds up its speed at the air record's acceleration
/// (here 40 m/s^2 up to 9 m/s) instead of flying at it at once.
#[test]
fn a_flier_that_is_not_a_boss_accelerates() {
    let far = |s| cb_band("Far", 500.0, s, 1.0);
    let flyer = Motion {
        abilities: MA_WALK | MA_FLY | MA_CAN_STRAFE_H,
        ..walker()
    };
    let (mut w, id) = world_with(vec![far(1.0)], vec![far(1.0)], 1, Some(flyer));
    let x = walked(&mut w, id, 0.1);
    // 40 m/s^2 for 0.1 s is 0.2 m; at once it would be 0.9 m.
    assert!(x > 0.05 && x < 0.5, "run-up: {x}");
}

#[test]
fn a_puppet_in_the_fly_pose_looks_its_bands_up_in_the_air_list_and_walks_its_air_speed() {
    let far = |s| cb_band("Far", 500.0, s, 1.0);
    let flyer = Motion {
        abilities: MA_WALK | MA_FLY | MA_CAN_STRAFE_H,
        ..walker()
    };
    // Land band (speed x2) and air band (x1): the flyer takes the air list and the air record's
    // 9 m/s; the walker the land list and the land record's 6..8 m/s (its random number decides).
    let (mut w, id) = world_with(vec![far(2.0)], vec![far(1.0)], 1, Some(flyer));
    assert_eq!(w.puppet(id).unwrap().medium(), Medium::Air);
    let x = walked(&mut w, id, 2.0);
    // Less the run-up of the air record's acceleration (T09-208).
    assert!((x - 18.0).abs() < 1.2 && x < 17.9, "air: {x}");
    let (mut w, id) = world_with(vec![far(2.0)], vec![far(1.0)], 1, Some(walker()));
    assert_eq!(w.puppet(id).unwrap().medium(), Medium::Land);
    let x = walked(&mut w, id, 2.0);
    assert!((24.0..=32.2).contains(&x), "land: {x}");
}

#[test]
fn a_behavior_ability_change_that_removes_flying_puts_the_puppet_back_on_the_ground() {
    let flyer = Motion {
        abilities: MA_WALK | MA_FLY | MA_CAN_STRAFE_H,
        ..walker()
    };
    let (mut w, id) = world_with(vec![], vec![], 1, Some(flyer));
    let puppet = w.puppet_mut(id).unwrap();
    assert_eq!(puppet.medium(), Medium::Air);
    puppet.actions.status.abilities = puppet.actions.status.abilities.changed(0, MA_FLY);
    assert_eq!(puppet.medium(), Medium::Land);
    assert_eq!(puppet.abilities(), MA_WALK | MA_CAN_STRAFE_H);
}

fn at_difficulty(w: &mut GameplayWorld, level: Difficulty) {
    w.set_spawn_effective(
        Effective::new(DifficultyTable::PC.get(level), &CoopScaling::NONE, 1).expect("one player"),
    );
}

#[test]
fn the_difficulty_s_enemy_speed_scales_evil_puppets_only_and_not_those_that_opt_out() {
    let at = |level, alignment, motion| {
        let (mut w, id) = world_with(
            vec![cb_band("Far", 500.0, 1.0, 1.0)],
            vec![],
            alignment,
            motion,
        );
        at_difficulty(&mut w, level);
        walked(&mut w, id, 2.0)
    };
    let base = at(Difficulty::Normal, 1, Some(walker()));
    // Serious: x1.25 (`dif_fEnemySpeedMultiplier` of the PC table).
    let serious = at(Difficulty::Serious, 1, Some(walker()));
    assert!((serious / base - 1.25).abs() < 0.02, "{base} -> {serious}");
    // Tourist x0.75.
    let tourist = at(Difficulty::Tourist, 1, Some(walker()));
    assert!((tourist / base - 0.75).abs() < 0.02, "{tourist}");
    // A good-aligned behaviour, and a record that opts out, are not scaled.
    let good = at(Difficulty::Serious, 0, Some(walker()));
    assert!((good / base - 1.0).abs() < 0.02, "{good}");
    let same = Motion {
        same_velocity_all_difficulties: true,
        ..walker()
    };
    let opted_out = at(Difficulty::Serious, 1, Some(same));
    assert!((opted_out / base - 1.0).abs() < 0.02, "{opted_out}");
}

// ---- the real install -----------------------------------------------------------------------------

/// Every distinct (parameter file, behaviour file, start state) the retail worlds place a puppet
/// with, and how many placements each has.
pub(crate) fn placed_triples(
    vfs: &dyn Vfs,
) -> std::collections::BTreeMap<(String, String, String), usize> {
    use ss2_sim::record::MemberKey;
    let mut out = std::collections::BTreeMap::new();
    for level in &ss2_vfs::levels::discover_levels(vfs).unwrap() {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let Ok(records) = ss2_sim::wld_records::world_records(&bytes) else {
            continue;
        };
        for r in &records {
            let text = |name: &str| match r.find(&MemberKey::named("SPuppetEntity", name)) {
                Some(RecordValue::File(p) | RecordValue::Text(p)) => p.clone(),
                _ => String::new(),
            };
            let ep = text("en_pppPuppetParams");
            if !ep.is_empty() {
                *out.entry((
                    ep,
                    text("en_pcbCharacterBehavior"),
                    text("en_idDefaultState"),
                ))
                .or_default() += 1;
            }
        }
    }
    out
}

/// Data-gated: the movement record of every placed enemy reads, the medium it answers is a medium
/// its own behaviour has bands for (so no puppet loses its bands to the new rule), and the speeds
/// it resolves are printed (land and air record, per file).
#[test]
fn every_placed_puppet_s_medium_has_bands_and_its_speeds_resolve() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let triples = placed_triples(&vfs);
    let (mut with_motion, mut air, mut air_placements, mut without_bands) = (0, 0, 0, Vec::new());
    let mut table = std::collections::BTreeMap::new();
    for ((ep, cb, st), n) in &triples {
        let Some(m) = Motion::read(&vfs, ep) else {
            continue;
        };
        with_motion += 1;
        let medium = m.medium(m.abilities);
        let name = ep.rsplit('/').next().unwrap_or(ep).to_string();
        let speed = |medium| {
            m.nominal_speed(medium, 0.5)
                .map_or("-".to_string(), |s| format!("{s:.2}"))
        };
        table.insert(
            name.clone(),
            format!(
                "{:?} abil {:#x} medium {medium:?} speed(rnd .5) land {} air {} allowed angle {}",
                m.model,
                m.abilities & 0x3f,
                speed(Medium::Land),
                speed(Medium::Air),
                m.allowed_angle,
            ),
        );
        if medium == Medium::Air {
            air += 1;
            air_placements += n;
        }
        if cb.is_empty() {
            continue;
        }
        let def = crate::behavior::load(&vfs, cb).unwrap();
        if def.states.is_empty() {
            continue;
        }
        let state = def.initial_state(if st.is_empty() { None } else { Some(st) });
        let s = &def.states[state];
        // T09-098: the puppets that may swim, and what their start state has for the water.
        if m.model == Model::Legged && m.abilities & MA_SWIM != 0 {
            eprintln!(
                "swimmer {name} ({n} placed): state {} has {} water bands, {} land bands",
                s.name,
                s.bands(Medium::Water).len(),
                s.bands(Medium::Land).len()
            );
        }
        let any = Medium::ALL.iter().any(|&md| !s.bands(md).is_empty());
        if any && s.bands(medium).is_empty() {
            without_bands.push(format!("{name} {}", s.name));
        }
    }
    for (name, row) in &table {
        eprintln!("{name:<30} {row}");
    }
    eprintln!(
        "{with_motion} of {} triples read a movement record; {air} are in the air medium \
         ({air_placements} placements)",
        triples.len()
    );
    assert!(
        without_bands.is_empty(),
        "puppets whose medium has no bands in their start state: {without_bands:?}"
    );
    // Worked numbers: Kleer walks 8.5..9.5 on land; the flying Kleer's land and air records are
    // both 7; Dragon's air record is 120.
    let read = |stem: &str| {
        let path = triples
            .keys()
            .map(|(ep, _, _)| ep)
            .find(|ep| ep.to_ascii_lowercase().ends_with(&format!("/{stem}.ep")))
            .unwrap_or_else(|| panic!("no placed {stem}"));
        Motion::read(&vfs, path).unwrap()
    };
    let kleer = read("kleer");
    assert_eq!(kleer.nominal_speed(Medium::Land, 0.0), Some(8.5));
    assert_eq!(kleer.nominal_speed(Medium::Land, 1.0), Some(9.5));
    let dragon = read("dragon");
    assert_eq!(dragon.medium(dragon.abilities), Medium::Air);
    assert_eq!(dragon.nominal_speed(Medium::Air, 0.3), Some(120.0));
    assert_eq!(dragon.nominal_speed(Medium::Land, 0.3), Some(12.0));
    let harpy = read("harpy");
    assert_eq!(harpy.medium(harpy.abilities), Medium::Air);
    assert!(harpy.same_velocity_all_difficulties);
    assert!(!kleer.same_velocity_all_difficulties);
}

// ---- breath and drowning (T09-410) ------------------------------------------------------------

/// An evil walker (no `MA_SWIM`) of 100 health with a 5 s breath, under water.
fn drowning_walker(keep_breath: Option<f32>) -> (GameplayWorld, EntityId) {
    let (mut w, id) = world_with(vec![], vec![], 1, Some(walker()));
    w.insert_fluid(
        ss2_sim::EntityId::new(9_000, 0),
        crate::fluids::Fluid {
            min: Vec3::new(-100.0, -5.0, -100.0),
            max: Vec3::new(100.0, 4.0, 100.0),
            density: 1000.0,
            damping: 0.85,
        },
    );
    let p = w.puppet_mut(id).unwrap();
    p.alignment = crate::entities::Alignment::Evil;
    p.health = 100.0;
    p.max_health = 100.0;
    p.keep_breath = keep_breath;
    (w, id)
}

/// `seconds` of contact and breath in quarter-second steps; the scheme sounds said meanwhile.
fn breathe(w: &mut GameplayWorld, seconds: f32) -> Vec<String> {
    let mut said = Vec::new();
    for _ in 0..(seconds * 4.0) as u32 {
        w.step_fluid_contacts();
        w.step_puppet_breath(0.25);
        said.extend(w.drain_sound_requests().into_iter().map(|r| r.scheme_id));
    }
    said
}

#[test]
fn a_puppet_with_a_breath_limit_drowns_a_tenth_of_its_health_a_second() {
    let (mut w, id) = drowning_walker(Some(5.0));
    // The first step starts the dive; 5.75 s of it later nothing is lost yet.
    let said = breathe(&mut w, 6.0);
    assert_eq!(w.puppet(id).unwrap().health, 100.0);
    assert_eq!(said, ["DiveIn", "UnderWaterBubbles", "Drown"]);
    // The step that crosses 6 s of the dive hurts by 10: no more for coming from nobody.
    breathe(&mut w, 0.25);
    assert_eq!(w.puppet(id).unwrap().health, 90.0);
    breathe(&mut w, 1.0);
    assert_eq!(w.puppet(id).unwrap().health, 80.0);
    // It drowns, and the death is settled like any other.
    breathe(&mut w, 8.0);
    assert!(w.puppet(id).is_none(), "dead");
    assert_eq!(w.sync_deaths(), 1);
}

#[test]
fn a_puppet_s_breath_is_seen_as_well_as_heard() {
    let (mut w, id) = drowning_walker(Some(5.0));
    w.puppet_mut(id).unwrap().params_path = Some("dino.ep".into());
    breathe(&mut w, 6.0);
    let seen = w.take_water_fx();
    // Bubbles at 3 s of the dive, the warning at 4 s, both at the eye.
    assert_eq!(
        seen.iter().map(|f| f.drown).collect::<Vec<_>>(),
        [false, true]
    );
    let feet = w.puppet(id).unwrap().position.y;
    assert!(seen.iter().all(|f| f.position.y > feet + 0.5), "{seen:?}");
    assert!(w.take_water_fx().is_empty());
}

#[test]
fn surfacing_inhales_and_starts_the_breath_again() {
    let (mut w, id) = drowning_walker(Some(5.0));
    breathe(&mut w, 4.0);
    w.puppet_mut(id).unwrap().position.y = 20.0;
    assert_eq!(breathe(&mut w, 0.25), ["DiveOut", "InhaleMedium"]);
    w.puppet_mut(id).unwrap().position.y = 0.0;
    breathe(&mut w, 6.0);
    assert_eq!(w.puppet(id).unwrap().health, 100.0);
}

#[test]
fn a_puppet_without_a_breath_limit_never_drowns() {
    let (mut w, id) = drowning_walker(None);
    assert!(breathe(&mut w, 30.0).is_empty());
    assert_eq!(w.puppet(id).unwrap().health, 100.0);
}

#[test]
fn the_ai_tick_runs_the_breath() {
    let (mut w, id) = drowning_walker(Some(5.0));
    let physics = QueryWorld::new();
    for _ in 0..40 {
        w.think_ai(&physics, &[], &AiProfile::default(), 0.25);
    }
    assert!(w.puppet(id).unwrap().health < 100.0);
}

#[test]
fn the_breath_period_is_the_body_record_s() {
    let file = |seconds: Option<f64>| {
        let breath = seconds.map(|s| {
            member(
                "SLeggedPuppetBodyParams",
                "pbp_fKeepBreathPeriod",
                ParamValue::Float(s),
            )
        });
        let body = ParamValue::Object(Box::new(ParamObject {
            class: "SLeggedPuppetBodyParams".into(),
            members: breath.into_iter().collect(),
        }));
        params(
            "SLeggedPuppetParams",
            vec![member("SLeggedPuppetParams", "lpp_lpbBody", body)],
        )
    };
    let period = crate::puppet_body::keep_breath_period;
    assert_eq!(period(&file(Some(5.0))), Some(5.0));
    assert_eq!(period(&file(Some(-1.0))), None, "no dive logic");
    assert_eq!(period(&file(None)), None, "no such member");
}

#[test]
fn data_gated_the_kleer_holds_its_breath_five_seconds_and_the_player_sixty() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let read = |file: &str| {
        crate::puppet_body::read_keep_breath_period(
            &vfs,
            &format!("Content/SeriousSam2/Databases/{file}"),
        )
    };
    assert_eq!(read("Puppets/Enemies/Kleer.ep"), Some(5.0));
    assert_eq!(read("EntityParams/PlayerPuppet.ep"), Some(60.0));
}

#[test]
fn the_retail_records_name_the_size_step_and_the_steering_radius() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let read = |path: &str| Motion::read(&vfs, path).expect(path);
    let big = read("content/seriousSam2/databases/puppets/enemies/tank_general_big.ep");
    assert_eq!((big.pass_speed, big.steer_radius), (25.0, 0.0));
    let kleer = read("content/seriousSam2/databases/puppets/enemies/kleer.ep");
    assert_eq!((kleer.pass_speed, kleer.steer_radius), (1.0, 0.0));
    let bomber = read("content/seriousSam2/databases/puppets/vehicles/simba_bomber.ep");
    assert_eq!((bomber.pass_speed, bomber.steer_radius), (1.0, 10.0));
    assert_eq!(bomber.steer_limit, Some(45.0_f32.to_radians()));
    assert_eq!(kleer.steer_limit, None);
}
