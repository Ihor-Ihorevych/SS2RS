//! Tests of the static models that break (hand-built records and setups).

use ss2_core::math::Mat4;
use ss2_sim::{RecordMember, Transform};

use super::*;
use crate::projectile::{DamageType, met};
use crate::props::Custom;

fn model(id: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(id, "CStaticModelEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

fn phase(name: &str, health: i32) -> PhaseData {
    PhaseData {
        model: name.into(),
        // Body type 0 takes a bullet in full.
        custom: Some(Custom {
            range: None,
            health,
            body_type: 0,
        }),
        breaks: true,
    }
}

/// A palm of two phases at the origin; its triangles are 0..2, then 2..4.
fn palm(serial: u32) -> StaticSetup {
    let around = Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0));
    StaticSetup {
        serial,
        phases: vec![phase("palm.mdl", 80), phase("stump.mdl", 10)],
        bounds: vec![around, around],
        triangles: vec![0..2, 2..4],
        scene_index: Some(0),
        stretch: 1.0,
    }
}

fn world(records: &[Record], setups: Vec<StaticSetup>) -> (GameplayWorld, Vec<EntityId>) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(records);
    let ids = report.entities.iter().map(|e| e.1.unwrap()).collect();
    world.set_event_log(true);
    world.register_static_breakables(setups);
    (world, ids)
}

fn hit(world: &mut GameplayWorld, amount: f32, damage_type: DamageType) {
    for target in world.damage_targets_mut() {
        target.receive_damage(DamageHit {
            impulse: None,
            amount,
            damage_type,
            dealer: PLAYER_TARGET,
            direction: Vec3::X,
            point: Vec3::ZERO,
        });
    }
}

fn destroyed(world: &mut GameplayWorld) -> Vec<EntityId> {
    world
        .take_event_log()
        .into_iter()
        .filter(|(name, _)| name == "Destroyed")
        .filter_map(|(_, id)| id)
        .collect()
}

#[test]
fn shots_break_a_model_into_its_next_phase_and_then_away() {
    let (mut world, ids) = world(&[model(1)], vec![palm(1)]);
    // Its own triangle is it, the next phase's is not yet.
    let shot = |triangle| ss2_physics::query::Hit {
        distance: 1.0,
        point: Vec3::ZERO,
        normal: Vec3::Y,
        material: ss2_physics::query::PhysMaterialId::default(),
        collider: None,
        started_overlapping: false,
        triangle: Some(triangle),
    };
    let targets = world.damage_target_refs();
    assert!(met(targets[0], &shot(1)) && !met(targets[0], &shot(2)));
    drop(targets);

    hit(&mut world, 50.0, DamageType::Piercing);
    assert!(world.settle_scenery().is_empty(), "80 health is not spent");
    hit(&mut world, 50.0, DamageType::Piercing);
    assert_eq!(world.settle_scenery(), [(0..2, false), (2..4, true)]);
    assert_eq!(world.broken_scenery().collect::<Vec<_>>(), [(0, 1)]);
    assert_eq!(destroyed(&mut world), [ids[0]]);
    assert!(!world.is_hidden(ids[0]), "a stump is left");

    hit(&mut world, 50.0, DamageType::Piercing);
    assert_eq!(world.settle_scenery(), [(2..4, false)]);
    assert!(world.is_hidden(ids[0]));
    assert!(world.damage_targets_mut().is_empty());
}

/// T06-068: a flare on a model goes with it.
#[test]
fn what_hangs_on_a_model_is_gone_once_it_breaks() {
    let (mut world, ids) = world(&[model(1), model(2)], vec![palm(1), palm(2)]);
    assert_eq!(world.hung_on_static(1), Some(Mat4::IDENTITY));
    world.action_for_test(MacroValue::Entity(ids[0]), "macDestroyOnePhase", &[]);
    world.action_for_test(MacroValue::Entity(ids[1]), "Disappear", &[]);
    world.settle_scenery();
    assert_eq!(world.hung_on_static(1), None, "broken");
    assert_eq!(world.hung_on_static(2), None, "made to disappear");
    assert_eq!(world.hung_on_static(99), Some(Mat4::IDENTITY), "not known");
}

#[test]
fn damage_far_apart_does_not_add_up() {
    let (mut world, _) = world(&[model(1)], vec![palm(1)]);
    hit(&mut world, 50.0, DamageType::Piercing);
    world.think_mechanisms(0.2);
    hit(&mut world, 50.0, DamageType::Piercing);
    assert!(world.settle_scenery().is_empty());
}

#[test]
fn a_kick_takes_every_phase_unless_a_script_says_otherwise() {
    let (mut world, ids) = world(&[model(1), model(2)], vec![palm(1), palm(2)]);
    world.action_for_test(
        MacroValue::Entity(ids[1]),
        "macDisableKickedDestructionCascading",
        &[],
    );
    hit(&mut world, 1000.0, DamageType::Kicking);
    world.sync_deaths();
    assert!(world.is_hidden(ids[0]));
    assert_eq!(world.static_breakable(ids[1]).unwrap().phase(), 1);
}

#[test]
fn a_model_with_destruction_disabled_stays_and_still_says_it_was_destroyed() {
    let kept = model(1).member(
        "CStaticModelProperties",
        "ep_bDisableDestruction",
        RecordValue::Int(1),
    );
    let (mut world, ids) = world(&[kept], vec![palm(1)]);
    hit(&mut world, 1000.0, DamageType::Piercing);
    assert!(world.settle_scenery().is_empty());
    assert_eq!(destroyed(&mut world), [ids[0]]);
}

#[test]
fn what_is_parented_to_a_model_breaks_with_it() {
    let child = Record {
        parent: Some(1),
        ..model(2)
    };
    let (mut world, ids) = world(&[model(1), child], vec![palm(1), palm(2)]);
    world.action_for_test(MacroValue::Entity(ids[0]), "macDestroyOnePhase", &[]);
    assert_eq!(world.static_breakable(ids[1]).unwrap().phase(), 1);
    assert_eq!(destroyed(&mut world), ids);
}

#[test]
fn reported_damage_is_said_once() {
    let (mut world, ids) = world(&[model(1)], vec![palm(1)]);
    world.action_for_test(MacroValue::Entity(ids[0]), "ReportDamage", &[]);
    hit(&mut world, 1.0, DamageType::Piercing);
    hit(&mut world, 1.0, DamageType::Piercing);
    for _ in 0..3 {
        world.think_triggers(0.05, Vec3::splat(100.0));
    }
    let log = world.take_event_log();
    let damaged = ("Damaged".to_string(), Some(ids[0]));
    assert_eq!(log.iter().filter(|e| **e == damaged).count(), 1);
}

#[test]
fn a_break_is_told_and_range_damage_leaves_a_blast() {
    let mut setup = palm(1);
    setup.stretch = 2.0;
    if let Some(custom) = &mut setup.phases[0].custom {
        custom.range = Some(crate::props::RangeDamage {
            damage: 40.0,
            hot_spot: 1.0,
            falloff: 5.0,
            impulse: 0.0,
            up_ratio: 0.0,
        });
    }
    let (mut world, ids) = world(&[model(1)], vec![setup]);
    hit(&mut world, 100.0, DamageType::Piercing);
    world.settle_scenery();
    let broke = world.take_model_breaks();
    assert_eq!((broke.len(), broke[0].stretch), (1, 2.0));
    assert_eq!(broke[0].model, "palm.mdl");
    let blasts = world.take_death_explosions();
    assert_eq!((blasts.len(), blasts[0].entity), (1, ids[0]));
    assert_eq!(blasts[0].explosion.damage, 40.0);

    // The stump has none.
    hit(&mut world, 100.0, DamageType::Piercing);
    world.settle_scenery();
    assert_eq!(world.take_model_breaks()[0].model, "stump.mdl");
    assert!(world.take_death_explosions().is_empty());
}

/// T09-855: a co-op client deals no damage, so it keeps no blast of a model that breaks on it.
#[test]
fn a_replica_keeps_no_blast_of_a_broken_model() {
    let mut setup = palm(1);
    if let Some(custom) = &mut setup.phases[0].custom {
        custom.range = Some(crate::props::RangeDamage {
            damage: 40.0,
            hot_spot: 1.0,
            falloff: 5.0,
            impulse: 0.0,
            up_ratio: 0.0,
        });
    }
    let (mut world, ids) = world(&[model(1)], vec![setup]);
    // T08-155: only the host's word breaks a model there.
    let mut told = world.replica_capture();
    told.breakables = vec![(ids[0], 1)];
    world.set_replica_mode(true);
    world.replica_apply(&told);
    world.settle_scenery();
    assert_eq!(world.static_breakable(ids[0]).unwrap().phase(), 1);
    // Its pieces and sounds come with the host's event, not twice.
    assert!(world.take_model_breaks().is_empty());
    assert!(world.take_death_explosions().is_empty());
}

/// A wall, a house, a bridge: a model whose destruction setup has no custom data (what every model
/// has that the original's `CanReceiveRangeDamage` and model damage routine skip) or is not on the
/// roster at all. T09-610.
fn wall(serial: u32) -> StaticSetup {
    let mut setup = palm(serial);
    for p in &mut setup.phases {
        p.custom = None;
    }
    setup
}

/// A house of the retail data: 50 health, body type 1 (shrugs off bullets, takes blasts).
fn house(serial: u32) -> StaticSetup {
    let mut setup = palm(serial);
    setup.phases[0].custom = Some(Custom {
        range: None,
        health: 50,
        body_type: 1,
    });
    setup
}

/// Every damage type of the original's table, to leave none out.
fn every_damage_type() -> Vec<DamageType> {
    (-1..=26).map(DamageType::from_raw).collect()
}

#[test]
fn a_model_with_no_destruction_data_takes_nothing_from_anything() {
    let (mut world, ids) = world(&[model(1)], vec![wall(1)]);
    for damage_type in every_damage_type() {
        hit(&mut world, 1.0e6, damage_type);
    }
    world.sync_deaths();
    assert!(world.settle_scenery().is_empty());
    assert!(destroyed(&mut world).is_empty());
    assert_eq!(world.static_breakable(ids[0]).unwrap().phase(), 0);
    assert!(!world.static_breakable(ids[0]).unwrap().damageable());
    assert!(!world.is_hidden(ids[0]));
}

#[test]
fn a_static_model_that_is_not_on_the_roster_is_no_target_at_all() {
    // Level geometry the level's models do not break: nothing to hit, so no bullet, rocket or
    // blast can reach a state to change.
    let (mut world, _) = world(&[model(1), model(2)], Vec::new());
    assert!(world.damage_targets_mut().is_empty());
    assert_eq!(world.static_breakables().count(), 0);
}

#[test]
fn a_house_shrugs_off_every_bullet_and_falls_to_a_blast() {
    let (mut world, ids) = world(&[model(1)], vec![house(1)]);
    // Body type 1: no effect from the piercing, cutting-edge and "bullet" groups, however many.
    for damage_type in [
        DamageType::Piercing,
        DamageType::Cut,
        DamageType::Drowning,
        DamageType::Heat,
        DamageType::Cold,
        DamageType::Electricity,
        DamageType::Acid,
        DamageType::Plasma,
        DamageType::Bullet,
        DamageType::SniperBullet,
        DamageType::Slug,
    ] {
        for _ in 0..50 {
            hit(&mut world, 1000.0, damage_type);
        }
    }
    world.sync_deaths();
    assert!(world.settle_scenery().is_empty());
    assert_eq!(world.static_breakable(ids[0]).unwrap().phase(), 0);
    // What the original lets a grenade or rocket do to a model flagged to break.
    hit(&mut world, 100.0, DamageType::Impact);
    assert!(!world.settle_scenery().is_empty());
    assert_eq!(world.static_breakable(ids[0]).unwrap().phase(), 1);
}

/// A grenade that goes off between a wall (no destruction data), a house whose record says
/// "Disable destruction" and a palm: the first two stand, the palm breaks.
/// T09-261 (`CStaticModelEntity::ReportDamage`, the targets of `1_5`): a model that cannot break joins the roster when
/// a script asks, tells of one direct hit and stays as it is; a blast beside it is not a hit.
#[test]
fn a_model_that_cannot_break_tells_of_a_direct_hit_when_asked() {
    use crate::projectile::{Explosion, apply_explosion};
    let (mut world, ids) = world(&[model(7), model(8)], Vec::new());
    assert!(world.take_unheard_statics().is_empty());
    world.action_for_test(MacroValue::Entity(ids[0]), "ReportDamage", &[]);
    assert_eq!(
        world.take_unheard_statics().into_iter().collect::<Vec<_>>(),
        [7]
    );
    assert!(world.take_unheard_statics().is_empty(), "asked for once");
    let revision = world.scenery_revision();
    let around = Aabb::new(Vec3::splat(-1.0), Vec3::splat(1.0));
    let setup = StaticSetup::telling(7, "doll.mdl", around, 4..6);
    assert_eq!(world.register_static_breakables(vec![setup]), 1);
    assert_eq!(world.scenery_revision(), revision, "it looks as it did");
    assert_eq!(world.static_breakables().count(), 0, "it does not break");
    assert!(world.damage_target_refs()[0].owns_triangle(5));

    let damaged = |world: &mut GameplayWorld| {
        for _ in 0..3 {
            world.think_triggers(0.05, Vec3::splat(100.0));
        }
        let log = world.take_event_log();
        log.iter().filter(|(name, _)| name == "Damaged").count()
    };
    let blast = Explosion {
        push: None,
        position: Vec3::Y * 2.0,
        owner: PLAYER_TARGET,
        direct_hit: None,
        direct_damage: 0.0,
        area_damage: 500.0,
        damage_hotspot: 10.0,
        damage_falloff: 20.0,
        damage_type: DamageType::Impact,
        range_damage_owner_multiplier: 1.0,
        direct_damage_owner_multiplier: 1.0,
        shooter: 0,
    };
    let physics = ss2_physics::query::QueryWorld::new();
    apply_explosion(&blast, &physics, &mut world.damage_targets_mut());
    assert_eq!(damaged(&mut world), 0, "a blast beside it");
    hit(&mut world, 1.0e6, DamageType::Piercing);
    hit(&mut world, 1.0e6, DamageType::Piercing);
    assert_eq!(damaged(&mut world), 1);
    assert!(world.settle_scenery().is_empty());
    assert!(!world.is_hidden(ids[0]));
    // Asked again it is armed at once.
    world.action_for_test(MacroValue::Entity(ids[0]), "ReportDamage", &[]);
    assert!(world.take_unheard_statics().is_empty());
    hit(&mut world, 1.0, DamageType::Piercing);
    assert_eq!(damaged(&mut world), 1);
}

#[test]
fn a_blast_breaks_only_what_the_data_and_the_record_let_break() {
    use crate::projectile::{Explosion, apply_explosion};
    let kept = model(2).member(
        "CStaticModelProperties",
        "ep_bDisableDestruction",
        RecordValue::Int(1),
    );
    let (mut world, ids) = world(
        &[model(1), kept, model(3)],
        vec![wall(1), house(2), palm(3)],
    );
    let blast = Explosion {
        push: None,
        position: Vec3::ZERO,
        owner: PLAYER_TARGET,
        direct_hit: None,
        direct_damage: 0.0,
        area_damage: 500.0,
        damage_hotspot: 10.0,
        damage_falloff: 20.0,
        damage_type: DamageType::Impact,
        range_damage_owner_multiplier: 1.0,
        direct_damage_owner_multiplier: 1.0,
        shooter: 0,
    };
    let physics = ss2_physics::query::QueryWorld::new();
    apply_explosion(&blast, &physics, &mut world.damage_targets_mut());
    world.settle_scenery();
    assert_eq!(
        world.static_breakable(ids[0]).unwrap().phase(),
        0,
        "the wall"
    );
    assert_eq!(
        world.static_breakable(ids[1]).unwrap().phase(),
        0,
        "the kept house"
    );
    assert_eq!(
        world.static_breakable(ids[2]).unwrap().phase(),
        1,
        "the palm"
    );
}

// T09-611: the owner's departure, the player's fire does not break the architecture.

const HOUSE_MODEL: &str =
    "Content/SeriousSam2/Models/Levels/01_Mdigbo/Architecture/House_04/house.mdl";
const BARREL_MODEL: &str =
    "Content/SeriousSam2/Models/Levels/01_Mdigbo/Objects/Barrel_01/barrel.mdl";

/// A static model of `model` that breaks at once from a blast (50 health, body type 1).
fn made_of(serial: u32, model: &str) -> StaticSetup {
    let mut setup = house(serial);
    setup.phases[0].model = model.into();
    setup
}

fn blast_by(world: &mut GameplayWorld, owner: TargetId) {
    use crate::projectile::{Explosion, apply_explosion};
    let blast = Explosion {
        push: None,
        position: Vec3::ZERO,
        owner,
        direct_hit: None,
        direct_damage: 0.0,
        area_damage: 500.0,
        damage_hotspot: 10.0,
        damage_falloff: 20.0,
        damage_type: DamageType::Impact,
        range_damage_owner_multiplier: 1.0,
        direct_damage_owner_multiplier: 1.0,
        shooter: 0,
    };
    let physics = ss2_physics::query::QueryWorld::new();
    apply_explosion(&blast, &physics, &mut world.damage_targets_mut());
    world.settle_scenery();
}

#[test]
fn the_rule_names_houses_towers_walls_and_ruins_and_nothing_small() {
    for yes in [
        HOUSE_MODEL,
        "models\\levels\\01_mdigbo\\architecture\\tower_20\\tower_20.mdl",
        "Models/Levels/06_Kronor/Architecture/Wall_09/wall.mdl",
        "Models/Levels/06_Kronor/Architecture/Building_01/building.mdl",
        "Models/Levels/05_Ellenier/Architecture/Ruin_06_1/ruin_06_1.mdl",
        "Models/Levels/02_Chifang/Architecture/Pillar_01/pillar.mdl",
    ] {
        assert!(is_architecture_model(yes), "{yes}");
    }
    for no in [
        BARREL_MODEL,
        "Models/Levels/01_Mdigbo/Plants/Palm_06/palm.mdl",
        "Models/Levels/04_Kleer/Architecture/Rock_14/rock.mdl",
        "Models/Levels/08_Sirius/Architecture/StreetLamp_01/streetlamp.mdl",
        "Models/Levels/05_Ellenier/Architecture/Fence_03/fence.mdl",
        "Models/Levels/05_Ellenier/Architecture/Well_01/well.mdl",
        "Models/Levels/05_Ellenier/Architecture/RuinsArDebris_01/debris.mdl",
        "Models/Generic/Architecture/Bones_02/bones.mdl",
        "palm.mdl",
        "",
    ] {
        assert!(!is_architecture_model(no), "{no}");
    }
}

#[test]
fn the_players_grenade_and_rocket_leave_a_house_standing() {
    let (mut world, ids) = world(&[model(1)], vec![made_of(1, HOUSE_MODEL)]);
    blast_by(&mut world, PLAYER_TARGET);
    for damage_type in every_damage_type() {
        hit(&mut world, 1.0e6, damage_type);
    }
    world.sync_deaths();
    assert!(world.settle_scenery().is_empty());
    assert!(destroyed(&mut world).is_empty());
    let house = world.static_breakable(ids[0]).unwrap();
    assert_eq!(house.phase(), 0);
    assert!(!house.is_destroyed());
    // The hit is still noted for the scripts that ask who hurt it.
    assert_eq!(house.last_damager, Some(PLAYER_TARGET));
}

#[test]
fn an_enemys_blast_still_breaks_a_house() {
    let (mut world, ids) = world(&[model(1)], vec![made_of(1, HOUSE_MODEL)]);
    blast_by(&mut world, TargetId(77));
    assert_eq!(world.static_breakable(ids[0]).unwrap().phase(), 1);
}

#[test]
fn a_script_still_breaks_a_house() {
    let (mut world, ids) = world(&[model(1)], vec![made_of(1, HOUSE_MODEL)]);
    assert!(world.break_static(ids[0], false));
    world.settle_scenery();
    assert_eq!(world.static_breakable(ids[0]).unwrap().phase(), 1);
    assert_eq!(destroyed(&mut world), vec![ids[0]]);
}

#[test]
fn the_players_blast_still_breaks_a_barrel() {
    let (mut world, ids) = world(&[model(1)], vec![made_of(1, BARREL_MODEL)]);
    blast_by(&mut world, PLAYER_TARGET);
    assert_eq!(world.static_breakable(ids[0]).unwrap().phase(), 1);
}

#[test]
fn the_departure_is_one_switch() {
    assert!(spares_from_player(true, HOUSE_MODEL, PLAYER_TARGET));
    // Off: the retail rule.
    assert!(!spares_from_player(false, HOUSE_MODEL, PLAYER_TARGET));
    // Only the player's hits, only architecture.
    assert!(!spares_from_player(true, HOUSE_MODEL, TargetId(5)));
    assert!(!spares_from_player(true, BARREL_MODEL, PLAYER_TARGET));
    const { assert!(PLAYER_FIRE_SPARES_ARCHITECTURE) };
}

/// T09-259: a tall kicker (Prince Chan) walking into something far lower than half its height
/// kicks it.
#[test]
fn a_tall_kicker_s_walking_kick_reaches_a_low_model() {
    use crate::entities::ride_kicks::Kicker;
    use crate::puppet_body::{Kick, PuppetBody};

    let walker = Record {
        placement: Some(Transform::from_translation([0.0, -1.0, 3.9])),
        ..Record::new(2, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(2))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100));
    let (mut world, ids) = world(&[model(1), walker], vec![palm(1)]);
    let puppet = world.puppet_mut(ids[1]).unwrap();
    puppet.hull = crate::hull::Hull {
        radius: 3.0,
        bottom: 0.0,
        top: 40.0,
        reach: 40.0,
    };
    let dealer = puppet.target_id();
    puppet.body = Some(PuppetBody {
        health_bar: Default::default(),
        stretch: 1.0,
        view_origin: Vec3::ZERO,
        view_sitting: None,
        pose_heights: None,
        shoot_target: Vec3::ZERO,
        forces_piercing_to_explode: false,
        piercing_resilience: 1.0,
        bones_move_hulls: false,
        look: None,
        max_health: None,
        healing: None,
        kick: Some(Kick {
            damage: 10.0,
            min_damage: 10.0,
            env_multiplier: 10_000.0,
            period: 0.1,
            period_non_puppets: 0.1,
            impulse: 0.0,
            launch_pitch: 0.0,
            launch_heading: 0.0,
            trampling: false,
            kick_all: false,
            explodes: false,
            kicked_multiplier: 1.0,
            min_speed_ratio: 0.01,
            max_speed_ratio: 1.0,
        }),
    });
    let v = Vec3::new(0.0, 0.0, -5.0);
    let kicks = world.kick_around(ids[1], [v, v], 5.0, dealer, Kicker::Puppet);
    assert_eq!(kicks.kicked, 1);
}

/// T06-066: an effect that hangs on a model ends when the model breaks, auto start or not, and its sound with it.
#[test]
fn an_effect_on_a_model_that_breaks_stops_emitting_and_sounding() {
    use super::super::level_flow::{EffectState, StaticSoundCommand};
    let sound = RecordMember {
        owner: "CEffectProperties".into(),
        name: "pes_pbsSound".into(),
        value: RecordValue::File("Sounds/Fire.wav".into()),
    };
    let fire = Record {
        parent: Some(1),
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(2, "CEffectEntity")
    }
    .member("CEffectEntity", "en_bAutoStart", RecordValue::Int(1))
    .member("CEffectProperties", "10", RecordValue::Struct(vec![sound]));
    let (mut world, ids) = world(&[model(1), fire], vec![palm(1)]);
    assert_eq!(world.effect_emitting(ids[1]), Some(true));
    let _ = world.take_static_sound_commands();
    world.action_for_test(MacroValue::Entity(ids[0]), "macDestroyOnePhase", &[]);
    let _ = world.settle_scenery();
    assert_eq!(world.effect_emitting(ids[1]), Some(false));
    assert_eq!(world.effect_state(ids[1]), Some(EffectState::Terminating));
    assert_eq!(
        world.take_static_sound_commands(),
        [StaticSoundCommand::Stop(ids[1])]
    );
}

/// T09-828: a break of every phase deals the blast of the first phase only.
#[test]
fn a_kick_through_every_phase_blasts_once() {
    let mut setup = palm(1);
    for p in &mut setup.phases {
        if let Some(custom) = &mut p.custom {
            custom.range = Some(crate::props::RangeDamage {
                damage: 40.0,
                hot_spot: 1.0,
                falloff: 5.0,
                impulse: 0.0,
                up_ratio: 0.0,
            });
        }
    }
    let (mut world, _) = world(&[model(1)], vec![setup]);
    hit(&mut world, 100.0, DamageType::Kicking);
    world.settle_scenery();
    assert_eq!(world.take_model_breaks().len(), 2);
    assert_eq!(world.take_death_explosions().len(), 1);
}

/// T09-855: the effects on a model end when a phase of it breaks, not on one that stays.
#[test]
fn an_effect_on_a_model_that_stays_goes_on() {
    let effect = |parent| {
        Record {
            parent: Some(parent),
            ..Record::new(2, "CEffectEntity")
        }
        .member("CEffectEntity", "en_bAutoStart", RecordValue::Int(1))
    };
    let kept = model(1).member(
        "CStaticModelProperties",
        "ep_bDisableDestruction",
        RecordValue::Int(1),
    );
    for (record, emits) in [(kept, true), (model(1), false)] {
        let (mut world, ids) = world(&[record, effect(1)], vec![palm(1)]);
        hit(&mut world, 1000.0, DamageType::Piercing);
        let _ = world.settle_scenery();
        assert_eq!(world.effect_emitting(ids[1]), Some(emits));
    }
}

/// T03-100: the point of a model that a kicker touches is the nearest point of its box, as the list of blast points
/// the default builds for it gives (it holds that one point), without making the list.
#[test]
fn a_kicker_touches_a_model_at_the_nearest_point_of_its_box() {
    let (world, _) = world(&[model(1)], vec![palm(1)]);
    let model = world.scenery.roster.values().next().expect("one model");
    let centres = [
        Vec3::ZERO,
        Vec3::new(40.0, 5.0, -9.0),
        Vec3::new(-3.0, -2.0, 1.5),
        model.bounds().center(),
        model.bounds().max + Vec3::splat(0.25),
    ];
    for centre in centres {
        let listed = model
            .blast_points_at(centre)
            .into_iter()
            .min_by(|a, b| a.distance(centre).total_cmp(&b.distance(centre)))
            .expect("a point");
        assert_eq!(model.kick_point_at(centre), listed);
    }
}

/// T08-116: a replica takes each model to the phase the host lists for it and no further: a
/// parent that is two phases on does not break its child on the replica once for each of them
/// when the host's child is one phase on (made-up data: say a script of the host kept it from
/// cascading).
#[test]
fn a_replica_does_not_break_a_child_more_than_the_host_did() {
    let child = Record {
        parent: Some(1),
        ..model(2)
    };
    let records = [model(1), child];
    let (host, ids) = world(&records, vec![palm(1), palm(2)]);
    let mut told = host.replica_capture();
    told.breakables = vec![(ids[0], 2), (ids[1], 1)];

    let (mut client, same) = world(&records, vec![palm(1), palm(2)]);
    client.set_replica_mode(true);
    assert_eq!(same, ids);
    client.replica_apply(&told);
    assert_eq!(client.static_breakable(ids[0]).unwrap().phase(), 2);
    assert_eq!(
        client.static_breakable(ids[1]).unwrap().phase(),
        1,
        "as the host has it"
    );
}
