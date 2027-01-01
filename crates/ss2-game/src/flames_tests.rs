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
    run_in(flames, puppet, seconds, 0.0)
}

/// As [`run`], with the puppet standing `wet` deep in water.
fn run_in(flames: &mut Flames, puppet: &mut Puppet, seconds: f32, wet: f32) -> Vec<TargetId> {
    let mut killed = Vec::new();
    let steps = (seconds * 100.0).round() as u32;
    for _ in 0..steps {
        let mut targets: [&mut dyn DamageTarget; 1] = [&mut *puppet];
        killed.extend(flames.step(0.01, PLAYER, &mut targets, &|_| wet, &|_| false));
    }
    killed
}

/// A spot `x` metres to the side of the feet.
fn at(x: f32) -> Vec3 {
    Vec3::new(x, 1.0, 0.0)
}

/// One hit, left alone: the flame lasts 4 s, so the puppet takes 5 heat damage at 1, 2, 3 and 4 s
/// and then stops hurting (hand-computed from `ffp_fApplyDamageIncrement` 1.0 and
/// `ffp_fFlameLifetime` 4.0). The entity itself stays, burning nothing.
#[test]
fn one_flame_burns_four_seconds_and_hurts_once_a_second() {
    let mut flames = Flames::new();
    let mut puppet = Puppet::new(7, 1000.0);
    flames.ignite(puppet.id, at(0.0));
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
    assert_eq!(flames.flame_count(puppet.id), 0, "no flame is left");
}

/// Hits in different places add flames up to five; with five burning another does nothing.
#[test]
fn hits_in_other_places_add_flames_up_to_five_and_no_more() {
    let mut flames = Flames::new();
    let id = TargetId(7);
    for i in 0..8 {
        flames.ignite(id, at(i as f32));
    }
    assert_eq!(flames.flame_count(id), MAX_FLAMES);
}

/// A hit within half a metre of a burning flame renews that flame instead of adding one.
#[test]
fn a_hit_beside_a_flame_renews_it() {
    let mut flames = Flames::new();
    let mut puppet = Puppet::new(7, 10_000.0);
    flames.ignite(puppet.id, at(0.0));
    run(&mut flames, &mut puppet, 3.0);
    flames.ignite(puppet.id, at(0.3));
    assert_eq!(flames.flame_count(puppet.id), 1);
    run(&mut flames, &mut puppet, 3.0);
    assert_eq!(
        flames.flame_count(puppet.id),
        1,
        "renewed at 3 s, alive at 6 s"
    );
    assert!(puppet.hits.len() >= 5, "{}", puppet.hits.len());
}

/// The entity lives twice the parameter (15 s); whatever the flames do it is gone then.
#[test]
fn the_entity_goes_out_after_fifteen_seconds_even_if_renewed() {
    let mut flames = Flames::new();
    let mut puppet = Puppet::new(7, 100_000.0);
    flames.ignite(puppet.id, at(0.0));
    for second in 0..16 {
        run(&mut flames, &mut puppet, 1.0);
        if second < 14 {
            flames.ignite(puppet.id, at(0.0));
        }
    }
    assert!(!flames.is_burning(puppet.id));
    assert!(puppet.hits.len() <= 16, "{}", puppet.hits.len());
    assert!(puppet.hits.len() >= 14, "{}", puppet.hits.len());
}

/// The damage timer waits while no flame burns: a puppet lit again later in the entity's life is
/// hurt at once, once per step, until the timer has caught up (read in the original).
#[test]
fn a_puppet_lit_again_is_hurt_at_once_until_the_timer_catches_up() {
    let mut flames = Flames::new();
    let mut puppet = Puppet::new(7, 100_000.0);
    flames.ignite(puppet.id, at(0.0));
    run(&mut flames, &mut puppet, 8.0);
    let before = puppet.hits.len();
    flames.ignite(puppet.id, at(0.0));
    run(&mut flames, &mut puppet, 0.05);
    assert!(puppet.hits.len() >= before + 3, "{}", puppet.hits.len());
}

/// Standing in water above 30 per cent puts the fire out without another blow; wading
/// shallower does not.
#[test]
fn deep_water_puts_the_fire_out_and_shallow_water_does_not() {
    let mut flames = Flames::new();
    let mut puppet = Puppet::new(7, 10_000.0);
    flames.ignite(puppet.id, at(0.0));
    run_in(&mut flames, &mut puppet, 1.5, 0.25);
    assert!(flames.is_burning(puppet.id));
    assert_eq!(puppet.hits.len(), 1);
    run_in(&mut flames, &mut puppet, 0.5, 0.31);
    assert!(!flames.is_burning(puppet.id), "out in the water");
    assert_eq!(puppet.hits.len(), 1, "no blow on the way out");
}

#[test]
fn a_fatal_application_reports_the_kill_and_the_body_burns_on() {
    let mut flames = Flames::new();
    let mut puppet = Puppet::new(7, 5.0);
    flames.ignite(puppet.id, at(0.0));
    let killed = run(&mut flames, &mut puppet, 1.5);
    assert_eq!(killed[0], puppet.id);
    // The body lies there: it burns without another kill, for what its flame has left.
    let mut none: [&mut dyn DamageTarget; 0] = [];
    assert!(
        flames
            .step(1.0, PLAYER, &mut none, &|_| 0.0, &|_| true)
            .is_empty()
    );
    assert_eq!(flames.flame_count(puppet.id), 1);
    flames.step(2.0, PLAYER, &mut none, &|_| 0.0, &|_| true);
    assert_eq!(flames.flame_count(puppet.id), 0, "the flame is out");
    // And once it is gone nothing burns.
    flames.step(0.1, PLAYER, &mut none, &|_| 0.0, &|_| false);
    assert!(!flames.is_burning(puppet.id));
}

#[test]
fn a_puppet_that_left_the_roster_stops_burning() {
    let mut flames = Flames::new();
    flames.ignite(TargetId(9), at(0.0));
    let mut none: [&mut dyn DamageTarget; 0] = [];
    assert!(
        flames
            .step(0.1, PLAYER, &mut none, &|_| 0.0, &|_| false)
            .is_empty()
    );
    assert!(flames.is_empty());
}

#[test]
fn a_bad_dt_changes_nothing() {
    let mut flames = Flames::new();
    flames.ignite(TargetId(9), at(0.0));
    let before = flames.clone();
    let mut none: [&mut dyn DamageTarget; 0] = [];
    for dt in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        flames.step(dt, PLAYER, &mut none, &|_| 0.0, &|_| false);
    }
    assert_eq!(flames, before);
}
