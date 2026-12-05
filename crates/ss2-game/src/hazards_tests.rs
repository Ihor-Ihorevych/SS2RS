use super::*;
use ss2_core::math::Quat;

fn id(i: u32) -> EntityId {
    EntityId::new(i, 0)
}

#[test]
fn a_killer_s_volume_moves_and_turns_with_its_placement() {
    // A box 10 wide, 2 high, 4 deep.
    let killer = Killer::new(1, [10.0, 2.0, 4.0], Mat4::IDENTITY);
    let at = |p: Vec3| Toucher::point(id(1), p, false);
    assert!(killer.touches(Mat4::IDENTITY, &at(Vec3::new(4.9, 0.0, 0.0))));
    assert!(!killer.touches(Mat4::IDENTITY, &at(Vec3::new(0.0, 0.0, 2.5))));
    let turned = Mat4::from_rotation_translation(
        Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        Vec3::new(100.0, 0.0, 0.0),
    );
    assert!(killer.touches(turned, &at(Vec3::new(100.0, 0.0, 4.9))));
    assert!(!killer.touches(turned, &at(Vec3::new(4.9, 0.0, 0.0))));
}

#[test]
fn a_periodic_killer_deals_its_first_damage_a_period_after_the_first_touch() {
    // `trigger-area-rules.md` test vector 1: period 1, amount 10.
    let mut killer = Killer::new(0, [2.0, 0.0, 0.0], Mat4::IDENTITY);
    killer.instant = false;
    killer.amount = 10.0;
    assert!(killer.is_periodic());
    let hits: Vec<f64> = (0..35)
        .map(|i| f64::from(i) * 0.1)
        .filter(|&t| killer.periodic_damage(id(1), t).is_some())
        .collect();
    assert_eq!(hits.len(), 3, "{hits:?}");
    for (hit, expected) in hits.iter().zip([1.0, 2.0, 3.0]) {
        assert!((hit - expected).abs() < 0.11, "{hits:?}");
    }
    // Back after a long absence: at once.
    assert_eq!(killer.periodic_damage(id(1), 20.0), Some(10.0));
    // A forgotten entity starts over.
    killer.forget(|_| false);
    assert_eq!(killer.periodic_damage(id(1), 40.0), None);
}

#[test]
fn a_killer_without_a_period_kills_with_the_abyss_type_when_it_is_one() {
    let mut killer = Killer::new(0, [2.0, 0.0, 0.0], Mat4::IDENTITY);
    assert!(!killer.is_periodic());
    assert_eq!(killer.lethal_type(), DamageType::Killer);
    killer.abyss = true;
    assert_eq!(killer.lethal_type(), DamageType::Abyss);
    killer.instant = false;
    killer.period = 0.0;
    assert!(!killer.is_periodic());
}

#[test]
fn a_shelter_wins_over_the_cold() {
    let zone = |size: f32, healing| Zone {
        min: Vec3::splat(-size),
        max: Vec3::splat(size),
        to_local: Mat4::IDENTITY,
        healing,
    };
    let zones = [zone(100.0, false), zone(2.0, true)];
    assert!(is_freezing(&zones, Vec3::new(10.0, 0.0, 0.0)));
    assert!(!is_freezing(&zones, Vec3::new(1.0, 0.0, 0.0)));
    assert!(!is_freezing(&zones, Vec3::new(200.0, 0.0, 0.0)));
}

#[test]
fn freezing_through_takes_a_minute_and_then_a_point_every_two_thirds_of_a_second() {
    let mut freezing = Freezing::default();
    let dt = 0.05;
    let mut hits = Vec::new();
    let mut time = 0.0_f32;
    while time < 62.5 {
        time += dt;
        if freezing.step(true, dt) {
            hits.push(time);
        }
    }
    assert_eq!(freezing.ratio(), 1.0);
    // Frozen at 60 s, then 1.5 points a second.
    assert!((hits[0] - 60.67).abs() < 0.2, "{hits:?}");
    assert_eq!(hits.len(), 3, "{hits:?}");
    // Thawing takes five seconds.
    for _ in 0..50 {
        assert!(!freezing.step(false, 0.05));
    }
    assert!(
        (freezing.ratio() - 0.5).abs() < 0.02,
        "{}",
        freezing.ratio()
    );
}
