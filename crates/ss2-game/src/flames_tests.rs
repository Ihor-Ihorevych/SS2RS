//! Unit tests of [`super::Flames`] (pure, no game data).

use super::*;
use ss2_physics::query::ColliderId;

struct Puppet {
    id: TargetId,
    health: f32,
    hits: Vec<(f32, DamageType)>,
}

impl Puppet {
    fn new(id: u64, health: f32) -> Self {
        Self {
            id: TargetId(id),
            health,
            hits: Vec::new(),
        }
    }
}

impl DamageTarget for Puppet {
    fn target_id(&self) -> TargetId {
        self.id
    }
    fn collider_id(&self) -> ColliderId {
        ColliderId(self.id.0)
    }
    fn position(&self) -> Vec3 {
        Vec3::ZERO
    }
    fn receive_damage(&mut self, hit: DamageHit) -> bool {
        self.hits.push((hit.amount, hit.damage_type));
        self.health -= hit.amount;
        self.health <= 0.0
    }
}

const PLAYER: TargetId = TargetId(0);

fn run(flames: &mut Flames, puppet: &mut Puppet, seconds: f32) -> Vec<TargetId> {
    let mut killed = Vec::new();
    let steps = (seconds * 100.0).round() as u32;
    for _ in 0..steps {
        let mut targets: [&mut dyn DamageTarget; 1] = [&mut *puppet];
        killed.extend(flames.step(0.01, PLAYER, &mut targets));
    }
    killed
}

/// One hit, left alone: the flame lasts 4 s, so the puppet takes 5 heat damage at 1, 2, 3 and 4 s
/// and then stops burning (hand-computed from `ffp_fApplyDamageIncrement` 1.0 and
/// `ffp_fFlameLifetime` 4.0).
#[test]
fn one_flame_burns_four_seconds_and_hurts_once_a_second() {
    let mut flames = Flames::new();
    let mut puppet = Puppet::new(7, 1000.0);
    flames.ignite(puppet.id);
    assert!(flames.is_burning(puppet.id));
    run(&mut flames, &mut puppet, 0.9);
    assert!(puppet.hits.is_empty(), "nothing before the first increment");
    run(&mut flames, &mut puppet, 0.2);
    assert_eq!(puppet.hits, vec![(5.0, DamageType::Heat)]);
    run(&mut flames, &mut puppet, 5.0);
    assert!(
        (3..=4).contains(&puppet.hits.len()),
        "the flame goes out after 4 s: {} hits",
        puppet.hits.len()
    );
    assert!(!flames.is_burning(puppet.id), "the entity is gone");
}

/// Hitting a burning puppet again adds flames up to five and then renews, never more than five;
/// a renewed flame keeps the fire (and the damage) going past the first flame's own 4 s.
#[test]
fn more_hits_add_flames_up_to_five_and_renew_after_that() {
    let mut flames = Flames::new();
    let mut puppet = Puppet::new(7, 10_000.0);
    for _ in 0..8 {
        flames.ignite(puppet.id);
    }
    assert_eq!(flames.flame_count(puppet.id), MAX_FLAMES);
    run(&mut flames, &mut puppet, 3.0);
    flames.ignite(puppet.id);
    run(&mut flames, &mut puppet, 3.0);
    assert!(
        flames.is_burning(puppet.id),
        "renewed at 3 s, still alive at 6 s"
    );
}

/// The flame entity itself lives 7.5 s whatever the flames do.
#[test]
fn the_entity_goes_out_after_seven_and_a_half_seconds_even_if_renewed() {
    let mut flames = Flames::new();
    let mut puppet = Puppet::new(7, 100_000.0);
    flames.ignite(puppet.id);
    for second in 0..8 {
        run(&mut flames, &mut puppet, 1.0);
        if second < 7 {
            flames.ignite(puppet.id);
        }
    }
    assert!(!flames.is_burning(puppet.id));
    assert!(puppet.hits.len() <= 8, "{}", puppet.hits.len());
}

#[test]
fn a_fatal_application_reports_the_kill_and_ends_the_fire() {
    let mut flames = Flames::new();
    let mut puppet = Puppet::new(7, 5.0);
    flames.ignite(puppet.id);
    let killed = run(&mut flames, &mut puppet, 1.5);
    assert_eq!(killed, vec![puppet.id]);
    assert!(!flames.is_burning(puppet.id));
}

#[test]
fn a_puppet_that_left_the_roster_stops_burning() {
    let mut flames = Flames::new();
    flames.ignite(TargetId(9));
    let mut none: [&mut dyn DamageTarget; 0] = [];
    assert!(flames.step(0.1, PLAYER, &mut none).is_empty());
    assert!(flames.is_empty());
}

#[test]
fn a_bad_dt_changes_nothing() {
    let mut flames = Flames::new();
    flames.ignite(TargetId(9));
    let before = flames.clone();
    let mut none: [&mut dyn DamageTarget; 0] = [];
    for dt in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        flames.step(dt, PLAYER, &mut none);
    }
    assert_eq!(flames, before);
}
