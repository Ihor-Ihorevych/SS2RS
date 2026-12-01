use super::*;
use ss2_physics::query::{DynamicCollider, PhysMaterialId, QueryWorld, Shape};
use ss2_physics::spatial::{Layers, TriMesh};
use ss2_physics::visibility::SightParams;
use ss2_sim::RecordMember;

fn no_bodies() -> BTreeSet<ColliderId> {
    BTreeSet::new()
}

fn base() -> Perception {
    Perception {
        min_cos: -1.0,
        sight: SightParams::default(),
    }
}

fn wall_at(z: f32) -> QueryWorld {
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

fn senses(sensitivity: Sensitivity) -> Senses {
    Senses {
        sensitivity,
        ..Senses::default()
    }
}

/// The common `.cb` triple of 58 files: active 250, sense 10.
const COMMON: Ranges = Ranges {
    active: 250.0,
    sense: 10.0,
};

/// A puppet at the origin facing -Z, its eye 1 unit up.
fn looker<'a>(senses: &'a Senses, ranges: Ranges, bodies: &'a BTreeSet<ColliderId>) -> Looker<'a> {
    Looker {
        senses,
        ranges,
        position: Vec3::ZERO,
        eye: Vec3::Y,
        forward: Vec3::NEG_Z,
        own_collider: ColliderId(0),
        bodies,
    }
}

fn found(senses: &Senses, ranges: Ranges, world: &QueryWorld, player: Vec3) -> Option<Sight> {
    let bodies = no_bodies();
    look_for_foe(&looker(senses, ranges, &bodies), &base(), world, &[player])
}

#[test]
fn the_sensitivity_enumeration_round_trips_and_an_unknown_value_is_standard() {
    for raw in 1..=8 {
        assert_eq!(i64::from(Sensitivity::from_raw(raw).raw()), raw);
    }
    assert_eq!(Sensitivity::from_raw(0), Sensitivity::Standard);
    assert_eq!(Sensitivity::from_raw(99), Sensitivity::Standard);
}

/// `brain-senses.md` test vectors: sensitivity 5 sees 100; sensitivity 4 its own short-sight
/// distance or, negative, the global 40; sensitivity 6 sees without limit.
#[test]
fn the_see_distance_follows_the_sensitivity() {
    assert_eq!(senses(Sensitivity::Standard).see_distance(), 100.0);
    let mut short = senses(Sensitivity::ShortSighted);
    short.short_sight_distance = 25.0;
    assert_eq!(short.see_distance(), 25.0);
    short.short_sight_distance = -15.0;
    assert_eq!(short.see_distance(), 40.0);
    assert_eq!(
        senses(Sensitivity::LongSighted).see_distance(),
        UNLIMITED_SIGHT
    );
    // The short-sight member only counts for sensitivity 4.
    let mut standard = senses(Sensitivity::Standard);
    standard.short_sight_distance = 25.0;
    assert_eq!(standard.see_distance(), 100.0);
}

/// The spec's field-of-view vector: 90 degrees rejects 50 degrees off the facing, takes 40; the
/// global 360 rejects nothing.
#[test]
fn the_field_of_view_is_the_full_angle() {
    let narrow = Senses {
        fov_override: 90.0,
        ..Senses::default()
    };
    let min_cos = narrow.min_cos();
    assert!(50.0_f32.to_radians().cos() < min_cos);
    assert!(40.0_f32.to_radians().cos() >= min_cos);
    assert!(Senses::default().min_cos() <= -0.999);
    assert_eq!(Senses::default().field_of_view(), 360.0);
}

#[test]
fn the_senses_are_read_off_a_puppet_record() {
    let mut record = Record::new(1, "SLeggedCharacterEntity");
    let mut put = |name: &str, value: RecordValue| {
        record
            .members
            .push(RecordMember::new("SPuppetEntity", name, value));
    };
    put("1300", RecordValue::Int(8));
    put("en_fFOVInstanceOverride", RecordValue::Float(90.0));
    put("en_fInstanceSenseRange", RecordValue::Float(20.0));
    put("en_fAllowedMovingRange", RecordValue::Float(5.0));
    put("en_bDisableThreatSoundCheck", RecordValue::Int(1));
    let read = Senses::from_record(&record);
    assert_eq!(read.sensitivity, Sensitivity::SeeThroughWalls);
    assert_eq!(read.fov_override, 90.0);
    assert_eq!(read.sense_range, 20.0);
    assert_eq!(
        read.short_sight_distance, -1.0,
        "a missing member is the default"
    );
    assert_eq!(read.allowed_moving_range, 5.0);
    assert!(read.sound_check_disabled);
    assert_eq!(
        Senses::from_record(&Record::new(2, "SLeggedCharacterEntity")),
        Senses::default()
    );
}

/// The spec's search vector: sensitivity 5, ranges 250 / 10, see distance 100: 300 is ignored, 8
/// is sensed, 60 with a clear line is seen, 150 is beyond the see distance.
#[test]
fn the_standard_search_follows_the_active_sense_and_see_distances() {
    let world = QueryWorld::new();
    let standard = senses(Sensitivity::Standard);
    let at = |z: f32| Vec3::new(0.0, 0.0, -z);
    assert_eq!(found(&standard, COMMON, &world, at(300.0)), None);
    let sensed = found(&standard, COMMON, &world, at(8.0)).unwrap();
    assert!(!sensed.line_of_sight, "sensed, not seen");
    assert!(
        found(&standard, COMMON, &world, at(60.0))
            .unwrap()
            .line_of_sight
    );
    assert_eq!(found(&standard, COMMON, &world, at(150.0)), None);
}

/// The active range is `d >= A`: exactly on it is ignored.
#[test]
fn a_candidate_on_the_active_range_is_ignored() {
    let world = QueryWorld::new();
    let seer = senses(Sensitivity::SeeThroughWalls);
    assert!(found(&seer, COMMON, &world, Vec3::new(0.0, 0.0, -249.0)).is_some());
    assert_eq!(
        found(&seer, COMMON, &world, Vec3::new(0.0, 0.0, -250.0)),
        None
    );
}

/// `Demo_0002`'s kamikazes: sensitivity 8 takes a player 115 units away behind a wall at once.
#[test]
fn a_puppet_that_sees_through_walls_takes_a_distant_player_behind_a_wall() {
    let world = wall_at(-50.0);
    let player = Vec3::new(0.0, 0.0, -115.0);
    let seer = found(
        &senses(Sensitivity::SeeThroughWalls),
        COMMON,
        &world,
        player,
    )
    .unwrap();
    assert_eq!(seer.index, 0);
    assert!(!seer.line_of_sight);
    // The standard puppet neither sees that far nor through the wall.
    assert_eq!(
        found(&senses(Sensitivity::Standard), COMMON, &world, player),
        None
    );
    assert_eq!(
        found(&senses(Sensitivity::LongSighted), COMMON, &world, player),
        None
    );
}

#[test]
fn a_long_sighted_puppet_sees_past_100_but_not_through_a_wall() {
    let open = QueryWorld::new();
    let player = Vec3::new(0.0, 0.0, -200.0);
    let long = senses(Sensitivity::LongSighted);
    assert!(found(&long, COMMON, &open, player).unwrap().line_of_sight);
    assert_eq!(found(&long, COMMON, &wall_at(-100.0), player), None);
}

#[test]
fn sensitivities_below_three_never_look_and_three_only_senses() {
    let world = QueryWorld::new();
    let near = Vec3::new(0.0, 0.0, -5.0);
    let far = Vec3::new(0.0, 0.0, -40.0);
    for dead in [Sensitivity::DeadHorse, Sensitivity::DamageOnly] {
        assert_eq!(found(&senses(dead), COMMON, &world, near), None);
    }
    let sense_only = senses(Sensitivity::DamageAndSense);
    assert!(found(&sense_only, COMMON, &world, near).is_some());
    assert_eq!(
        found(&sense_only, COMMON, &world, far),
        None,
        "never by sight"
    );
}

#[test]
fn the_instance_sense_range_replaces_the_behaviours() {
    let world = QueryWorld::new();
    let mut sensed = senses(Sensitivity::DamageAndSense);
    let player = Vec3::new(0.0, 0.0, -30.0);
    assert_eq!(found(&sensed, COMMON, &world, player), None);
    sensed.sense_range = 40.0;
    assert!(found(&sensed, COMMON, &world, player).is_some());
}

#[test]
fn the_field_of_view_override_rejects_a_player_behind() {
    let world = QueryWorld::new();
    let narrow = Senses {
        fov_override: 90.0,
        ..Senses::default()
    };
    let behind = Vec3::new(0.0, 0.0, 30.0);
    let ahead = Vec3::new(0.0, 0.0, -30.0);
    assert_eq!(found(&narrow, COMMON, &world, behind), None);
    assert!(found(&narrow, COMMON, &world, ahead).is_some());
    // The sense range needs no field of view.
    assert!(found(&narrow, COMMON, &world, Vec3::new(0.0, 0.0, 5.0)).is_some());
}

#[test]
fn the_nearest_of_several_players_is_the_foe() {
    let world = QueryWorld::new();
    let s = senses(Sensitivity::Standard);
    let players = [Vec3::new(0.0, 0.0, -60.0), Vec3::new(0.0, 0.0, -30.0)];
    let bodies = no_bodies();
    let sight = look_for_foe(&looker(&s, COMMON, &bodies), &base(), &world, &players).unwrap();
    assert_eq!(sight.index, 1);
}

#[test]
fn a_puppet_that_has_a_foe_needs_only_a_clear_line_to_keep_it() {
    let far = Vec3::new(0.0, 0.0, -180.0);
    let bodies = no_bodies();
    let tracked = |world: &QueryWorld, sensitivity: Sensitivity| {
        let s = senses(sensitivity);
        track_foe(&looker(&s, COMMON, &bodies), &base(), world, 0, far)
    };
    assert!(
        tracked(&QueryWorld::new(), Sensitivity::Standard).is_some(),
        "no range limit once it is a foe"
    );
    assert!(
        tracked(&wall_at(-90.0), Sensitivity::Standard).is_none(),
        "a wall hides it"
    );
    let through = tracked(&wall_at(-90.0), Sensitivity::SeeThroughWalls).unwrap();
    assert!(!through.line_of_sight);
}

fn body(id: u64, at: Vec3) -> DynamicCollider {
    DynamicCollider {
        id: ColliderId(id),
        layers: Layers::BODY,
        shape: Shape::Sphere { radius: 0.6 },
        position: at,
        material: PhysMaterialId(0),
    }
}

/// `Demo_0002`'s pile: neighbours within a unit of the eye did not let a puppet see the player
/// beside it. A body does not block the line; another kind of dynamic collider still does.
#[test]
fn a_crowd_does_not_hide_a_player_from_its_members() {
    let player = Vec3::new(0.0, 0.0, -20.0);
    let mut world = QueryWorld::new();
    world.set_dynamic(vec![
        body(1, Vec3::new(0.0, 1.0, -1.0)),
        body(2, Vec3::new(0.0, 1.0, -5.0)),
    ]);
    let bodies: BTreeSet<ColliderId> = [ColliderId(1), ColliderId(2)].into();
    let s = senses(Sensitivity::Standard);
    let sees = |world: &QueryWorld, bodies: &BTreeSet<ColliderId>| {
        look_for_foe(&looker(&s, COMMON, bodies), &base(), world, &[player]).is_some()
    };
    assert!(
        !sees(&world, &no_bodies()),
        "an opaque neighbour blocks the line"
    );
    assert!(sees(&world, &bodies), "a puppet's body does not");

    // A door (a body-layer collider that is no puppet) still blocks.
    let mut with_door = QueryWorld::new();
    with_door.set_dynamic(vec![
        body(1, Vec3::new(0.0, 1.0, -1.0)),
        body(9, Vec3::new(0.0, 1.0, -10.0)),
    ]);
    assert!(!sees(&with_door, &bodies));
}

/// The alignment table of `brain-senses.md` section 7 (not symmetric).
#[test]
fn the_alignment_rule_is_not_symmetric() {
    use Alignment::{Evil, Good, Neutral, SemiNeutral};
    assert!(can_be_enemy_to_alignment(Good, Evil));
    assert!(can_be_enemy_to_alignment(Evil, Good));
    assert!(!can_be_enemy_to_alignment(Good, Good));
    assert!(can_be_enemy_to_alignment(SemiNeutral, Evil));
    assert!(!can_be_enemy_to_alignment(Evil, SemiNeutral));
    assert!(!can_be_enemy_to_alignment(SemiNeutral, Good));
    for other in [Good, Evil, SemiNeutral, Neutral] {
        assert!(!can_be_enemy_to_alignment(Neutral, other));
        assert!(!can_be_enemy_to_alignment(other, Neutral));
    }
}

#[test]
fn a_threat_sound_is_heard_by_the_standard_and_ignored_by_the_deaf() {
    let near = 50.0;
    assert_eq!(
        threat_sound_reaction(&senses(Sensitivity::Standard), near),
        Heard::JoinsIfSeen
    );
    assert_eq!(
        threat_sound_reaction(&senses(Sensitivity::HearThroughWalls), near),
        Heard::Joins
    );
    for deaf in [
        Sensitivity::DeadHorse,
        Sensitivity::DamageOnly,
        Sensitivity::DamageAndSense,
    ] {
        assert_eq!(threat_sound_reaction(&senses(deaf), near), Heard::Ignored);
    }
    let muted = Senses {
        sound_check_disabled: true,
        ..Senses::default()
    };
    assert_eq!(threat_sound_reaction(&muted, near), Heard::Ignored);
    // A short-sighted puppet hears only within its short-sight distance (40 here).
    let short = senses(Sensitivity::ShortSighted);
    assert_eq!(threat_sound_reaction(&short, 30.0), Heard::JoinsIfSeen);
    assert_eq!(threat_sound_reaction(&short, 80.0), Heard::Ignored);
}

#[test]
fn a_scream_carries_strictly_less_than_the_threat_distance() {
    let at = |d: f32| Vec3::new(d, 0.0, 0.0);
    assert!(within_scream(Vec3::ZERO, at(99.9)));
    assert!(!within_scream(Vec3::ZERO, at(100.0)));
}
