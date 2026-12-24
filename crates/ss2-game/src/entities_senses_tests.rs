use ss2_core::math::Vec3;
use ss2_physics::query::QueryWorld;
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use crate::ai::AiProfile;
use crate::entities::GameplayWorld;

fn puppet(id: u32, at: Vec3, extra: &[(&str, i64)]) -> Record {
    puppet_of(id, at, 1, extra)
}

fn puppet_of(id: u32, at: Vec3, alignment: i64, extra: &[(&str, i64)]) -> Record {
    let mut record = Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member(
        "SPuppetEntity",
        "en_baAlignment",
        RecordValue::Int(alignment),
    );
    for &(name, value) in extra {
        record = record.member("SPuppetEntity", name, RecordValue::Int(value));
    }
    record
}

fn world_of(records: &[Record]) -> (GameplayWorld, Vec<EntityId>) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(records);
    let ids = report.entities.iter().map(|&(_, id)| id.unwrap()).collect();
    for (record, &id) in records.iter().zip(&ids) {
        let at = record.placement.unwrap().translation;
        world.puppet_mut(id).unwrap().position = Vec3::from_array(at);
    }
    (world, ids)
}

fn run(world: &mut GameplayWorld, player: Vec3, seconds: f32) {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    for _ in 0..(seconds * 60.0).round() as usize {
        let _ = world.think_ai(&physics, &[player], &profile, 1.0 / 60.0);
    }
}

fn foe_of(world: &GameplayWorld, id: EntityId) -> Option<usize> {
    world
        .puppet(id)
        .unwrap()
        .blackboard
        .foe
        .map(|foe| match foe {
            crate::foe::Foe::Player(index) => index,
            crate::foe::Foe::Puppet(other) => panic!("fights puppet {other:?}"),
        })
}

/// `Demo_0002`'s kamikaze group: placed with sensitivity 8, a player 120 units away is its foe
/// from the first tick, where the standard puppet (sight 100) stands idle.
#[test]
fn a_puppet_that_sees_through_walls_has_a_distant_player_as_its_foe_at_once() {
    let (mut world, ids) = world_of(&[
        puppet(1, Vec3::ZERO, &[("1300", 8)]),
        puppet(2, Vec3::new(0.0, 0.0, 5.0), &[("1300", 5)]),
    ]);
    // The reaction delay (0.5 s) passes first.
    run(&mut world, Vec3::new(120.0, 0.0, 0.0), 0.7);
    assert_eq!(foe_of(&world, ids[0]), Some(0));
    assert_eq!(foe_of(&world, ids[1]), None, "the standard puppet sees 100");
}

#[test]
fn a_puppet_that_never_looks_keeps_no_foe() {
    let (mut world, ids) = world_of(&[puppet(1, Vec3::ZERO, &[("1300", 1)])]);
    run(&mut world, Vec3::new(5.0, 0.0, 0.0), 0.5);
    assert_eq!(foe_of(&world, ids[0]), None);
}

/// A neutral puppet is nobody's enemy (`CanBeEnemyToMyAlignment`): a player beside it is no foe.
#[test]
fn a_neutral_puppet_takes_no_player_as_its_foe() {
    let (mut world, ids) = world_of(&[
        puppet_of(1, Vec3::ZERO, 2, &[("1300", 8)]),
        puppet(2, Vec3::new(0.0, 0.0, 3.0), &[("1300", 8)]),
    ]);
    run(&mut world, Vec3::new(10.0, 0.0, 0.0), 0.7);
    assert_eq!(foe_of(&world, ids[0]), None);
    assert_eq!(foe_of(&world, ids[1]), Some(0));
}

/// The scream: after its foe is a second or two old a puppet tells the ones within 100 units that
/// are looking for a foe, who take the player as theirs when a clear line reaches it, though
/// they are farther than their own sight from it.
#[test]
fn a_puppet_that_has_had_its_foe_a_while_wakes_the_group_around_it() {
    let player = Vec3::new(140.0, 0.0, 0.0);
    let (mut world, ids) = world_of(&[
        // The screamer sees through walls: the player is its foe at once.
        puppet(1, Vec3::new(100.0, 0.0, 0.0), &[("1300", 8)]),
        // About 85 from the screamer, 110 from the player: beyond its own sight of 100.
        puppet(2, Vec3::new(30.0, 0.0, 0.0), &[("1300", 5)]),
        // The same, but it ignores threat sounds.
        puppet(
            3,
            Vec3::new(30.0, 0.0, 1.0),
            &[("1300", 5), ("en_bDisableThreatSoundCheck", 1)],
        ),
        // 150 from the screamer: out of earshot.
        puppet(4, Vec3::new(-50.0, 0.0, 0.0), &[("1300", 5)]),
    ]);
    run(&mut world, player, 0.8);
    assert_eq!(foe_of(&world, ids[0]), Some(0));
    for id in &ids[1..] {
        assert_eq!(foe_of(&world, *id), None, "nobody has screamed yet");
    }
    // The scream comes 1 s and its random share after the screamer's foe, and the hearer
    // waits out its own reaction delay.
    run(&mut world, player, 2.5);
    assert_eq!(foe_of(&world, ids[1]), Some(0), "the hearer joins");
    assert_eq!(foe_of(&world, ids[2]), None, "the sound check is off");
    assert_eq!(foe_of(&world, ids[3]), None, "out of earshot");
}

/// A wall across the puppet's way to the player, 20 units in front of the puppet (along -z).
fn wall_world() -> QueryWorld {
    use ss2_physics::query::PhysMaterialId;
    use ss2_physics::spatial::TriMesh;
    let z = -20.0;
    let v = [
        Vec3::new(-50.0, -50.0, z),
        Vec3::new(50.0, -50.0, z),
        Vec3::new(50.0, 50.0, z),
        Vec3::new(-50.0, 50.0, z),
    ];
    let mut w = QueryWorld::new();
    w.set_static(
        TriMesh::new(&v, &[0, 1, 2, 0, 2, 3]).unwrap(),
        vec![PhysMaterialId(0); 2],
    )
    .unwrap();
    w
}

fn run_in(world: &mut GameplayWorld, physics: &QueryWorld, player: Vec3, seconds: f32) {
    let profile = AiProfile::default();
    for _ in 0..(seconds * 60.0).round() as usize {
        let _ = world.think_ai(physics, &[player], &profile, 1.0 / 60.0);
    }
}

/// A shot the puppet cannot place its shooter from but that comes from a place it sees: it walks
/// there (`BS_EXAMINE_THREAT_SOUND`), and the walk ends at the point.
#[test]
fn a_puppet_that_hears_a_shot_it_cannot_place_a_foe_from_walks_to_it() {
    let physics = wall_world();
    // The player is behind the wall; the shot's origin is on the puppet's side of it.
    let player = Vec3::new(0.0, 0.0, -40.0);
    let origin = Vec3::new(10.0, 0.0, 5.0);
    let (mut world, ids) = world_of(&[
        puppet(1, Vec3::ZERO, &[("1300", 5)]),
        // Tied to its place: it does not leave it.
        puppet(2, Vec3::new(0.0, 0.0, 1.0), &[("1300", 5)]).member(
            "SPuppetEntity",
            "en_fAllowedMovingRange",
            RecordValue::Float(5.0),
        ),
        // Ignores threat sounds.
        puppet(
            3,
            Vec3::new(0.0, 0.0, 2.0),
            &[("1300", 5), ("en_bDisableThreatSoundCheck", 1)],
        ),
    ]);
    run_in(&mut world, &physics, player, 0.3);
    assert_eq!(foe_of(&world, ids[0]), None, "the wall hides the player");
    world.emit_player_shot(origin);
    run_in(&mut world, &physics, player, 0.1);
    assert_eq!(
        world.puppet(ids[0]).unwrap().examine.map(|e| e.point),
        Some(origin)
    );
    assert!(world.puppet(ids[1]).unwrap().examine.is_none());
    assert!(world.puppet(ids[2]).unwrap().examine.is_none());
    run_in(&mut world, &physics, player, 15.0);
    let puppet = world.puppet(ids[0]).unwrap();
    assert!(puppet.examine.is_none(), "the walk ended");
    assert!(
        (puppet.position - origin).length() < 1.0,
        "it stands at the sound: {:?}",
        puppet.position
    );
    assert_eq!(foe_of(&world, ids[0]), None);
}

/// T09-822: a turret ignores every threat sound and a patrol does not stop for one, though both
/// hear through walls; a standing walker takes the shooter as its foe.
#[test]
fn a_turret_and_a_patrol_take_no_foe_from_a_shot() {
    let physics = wall_world();
    let player = Vec3::new(0.0, 0.0, -40.0);
    let mut turret = puppet(2, Vec3::new(0.0, 0.0, 1.0), &[("1300", 7)]);
    turret.class = crate::turret::TURRET_CLASS.into();
    let (mut world, ids) = world_of(&[
        puppet(1, Vec3::ZERO, &[("1300", 7)]),
        turret,
        puppet(3, Vec3::new(0.0, 0.0, 2.0), &[("1300", 7)]),
    ]);
    run_in(&mut world, &physics, player, 0.3);
    world.puppet_mut(ids[2]).unwrap().patrol.brain = Some(crate::patrol::BrainPatrol {
        goal: None,
        macro_started: false,
        braking: false,
        arrived: false,
    });
    world.emit_player_shot(player);
    run_in(&mut world, &physics, player, 1.5);
    assert_eq!(foe_of(&world, ids[0]), Some(0), "it hears through the wall");
    assert_eq!(foe_of(&world, ids[1]), None, "a turret ignores sounds");
    assert_eq!(foe_of(&world, ids[2]), None, "a patrol goes on");
}

/// Data-gated census of the senses the retail worlds place (`brain_senses_verify.py` counts the
/// same members): every placed puppet record reads, the sensitivities add up, and the kamikaze of
/// `Demo_0002`'s village is placed with sensitivity 8 (sees through walls).
#[test]
fn the_retail_worlds_place_their_puppets_with_the_senses_the_spec_counts() {
    use crate::senses::{Senses, Sensitivity};
    use ss2_sim::record::MemberKey;
    use ss2_vfs::Vfs;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut by_sensitivity = [0_usize; 9];
    let (mut placed, mut kamikaze, mut kamikaze_see_through) = (0, 0, 0);
    let (mut sound_off, mut sense_override, mut fov_override) = (0, 0, 0);
    for level in &ss2_vfs::levels::discover_levels(&vfs).unwrap() {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let Ok(records) = ss2_sim::wld_records::world_records(&bytes) else {
            continue;
        };
        for record in &records {
            let params = match record.find(&MemberKey::named("SPuppetEntity", "en_pppPuppetParams"))
            {
                Some(RecordValue::File(p) | RecordValue::Text(p)) => p.clone(),
                _ => continue,
            };
            let senses = Senses::from_record(record);
            placed += 1;
            by_sensitivity[usize::from(senses.sensitivity.raw())] += 1;
            sound_off += usize::from(senses.sound_check_disabled);
            sense_override += usize::from(senses.sense_range >= 0.0);
            fov_override += usize::from(senses.fov_override >= 0.0);
            if params.ends_with("/Kamikaze.ep") {
                kamikaze += 1;
                kamikaze_see_through +=
                    usize::from(senses.sensitivity == Sensitivity::SeeThroughWalls);
            }
        }
    }
    eprintln!(
        "T09-109: {placed} placed puppets; by sensitivity {:?}; sound check off {sound_off}, \
         instance sense range {sense_override}, field of view override {fov_override}; \
         {kamikaze_see_through} of {kamikaze} Kamikaze see through walls",
        &by_sensitivity[1..]
    );
    assert!(placed > 2000);
    assert_eq!(by_sensitivity.iter().sum::<usize>(), placed);
    assert!(
        by_sensitivity[8] > 0 && by_sensitivity[6] > 0,
        "the long and see-through sighted exist"
    );
    assert!(kamikaze > 0 && kamikaze_see_through > 0);
}

/// Data-gated: the alignment the placed record gives a puppet against the one of its `.cb`. The foe
/// search asks the puppet's own (`CanBecomeMyEnemy`), so a puppet with an evil behaviour placed as
/// anything else would never take the player as a foe: print how often that happens.
#[test]
fn the_placed_alignments_of_the_puppets_with_a_behaviour_agree_with_their_behaviours() {
    use ss2_sim::record::MemberKey;
    use ss2_vfs::Vfs;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut table: std::collections::BTreeMap<(u32, i64), usize> =
        std::collections::BTreeMap::new();
    let mut cache: std::collections::BTreeMap<String, Option<u32>> =
        std::collections::BTreeMap::new();
    for level in &ss2_vfs::levels::discover_levels(&vfs).unwrap() {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let Ok(records) = ss2_sim::wld_records::world_records(&bytes) else {
            continue;
        };
        for r in &records {
            let (
                Some(RecordValue::File(cb) | RecordValue::Text(cb)),
                Some(RecordValue::Int(placed)),
            ) = (
                r.find(&MemberKey::named(
                    "SPuppetEntity",
                    "en_pcbCharacterBehavior",
                )),
                r.find(&MemberKey::named("SPuppetEntity", "en_baAlignment")),
            )
            else {
                continue;
            };
            let behaviour = cache
                .entry(cb.clone())
                .or_insert_with(|| crate::behavior::load(&vfs, cb).ok().map(|d| d.alignment))
                .unwrap_or(99);
            *table.entry((behaviour, *placed)).or_default() += 1;
        }
    }
    eprintln!("T09-109: (behaviour alignment, placed alignment) -> puppets: {table:?}");
    assert!(!table.is_empty());
}

/// An alarm entity is a sound about nobody: a puppet within its radius that looks for a foe walks
/// to it when a ray is clear (sensitivity 7 without the ray test); one out of reach, tied to a
/// place or deaf does not.
#[test]
fn a_puppet_that_hears_an_alarm_walks_to_it() {
    let physics = wall_world();
    let player = Vec3::new(0.0, 0.0, -40.0);
    let origin = Vec3::new(10.0, 0.0, 5.0);
    let (mut world, ids) = world_of(&[
        puppet(1, Vec3::ZERO, &[("1300", 5)]),
        // The alarm's own radius is 30: this one is 50 away.
        puppet(2, Vec3::new(60.0, 0.0, 5.0), &[("1300", 5)]),
        puppet(
            3,
            Vec3::new(0.0, 0.0, 2.0),
            &[("1300", 5), ("en_bDisableThreatSoundCheck", 1)],
        ),
    ]);
    run_in(&mut world, &physics, player, 0.3);
    world.emit_alarm(origin, 30.0);
    run_in(&mut world, &physics, player, 0.1);
    assert_eq!(
        world.puppet(ids[0]).unwrap().examine.map(|e| e.point),
        Some(origin)
    );
    assert!(
        world.puppet(ids[1]).unwrap().examine.is_none(),
        "out of reach"
    );
    assert!(world.puppet(ids[2]).unwrap().examine.is_none(), "deaf");
    assert_eq!(foe_of(&world, ids[0]), None, "an alarm names no foe");
}

/// A puppet that dies makes a sound of radius 100 about itself, once, kept as it was.
#[test]
fn a_dying_puppet_makes_one_threat_sound_about_itself() {
    let (mut world, ids) = world_of(&[puppet(1, Vec3::new(5.0, 0.0, 0.0), &[("1300", 5)])]);
    world.puppet_mut(ids[0]).unwrap().alive = false;
    world.sync_deaths();
    world.sync_deaths();
    assert_eq!(world.threat_sounds.len(), 1);
    let sound = &world.threat_sounds[0];
    assert_eq!(sound.radius, crate::senses::PUPPET_THREAT_DISTANCE);
    match &sound.about {
        super::Subject::Dying(c) => assert_eq!(c.foe, crate::foe::Foe::Puppet(ids[0])),
        other => panic!("{other:?}"),
    }
}
