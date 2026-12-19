//! Unit tests (pure) and data-gated tests (`ss2_testkit::require_game_data!()`, skip cleanly
//! without `SS2_DATA_DIR`) of the beam gun.

use super::*;
use crate::weapon_state::{
    AmmoSource, BeamTiming, WeaponEvent, WeaponMachine, WeaponState, WeaponTimingParams,
};
use ss2_physics::query::{DynamicCollider, QueryWorld, Shape};
use ss2_physics::spatial::{Layers, TriMesh};

const OWNER_ID: TargetId = TargetId(0);

/// The retail numbers, written out for the pure tests.
fn retail() -> BeamParams {
    BeamParams {
        damage: 14.0,
        damage_period: 0.05,
        radius: 0.1,
        range: 100.0,
        drain_period: 0.1,
        model: None,
        hit_event: "BeamHit".into(),
        miss_effect: None,
        loop_event: "Fire".into(),
        start_event: "FireStart".into(),
        stop_event: "FireStop".into(),
    }
}

struct Body {
    id: u64,
    taken: f32,
    hits: u32,
    stops: bool,
}

impl Body {
    fn new(id: u64) -> Self {
        Self {
            id,
            taken: 0.0,
            hits: 0,
            stops: false,
        }
    }
}

impl DamageTarget for Body {
    fn target_id(&self) -> TargetId {
        TargetId(self.id)
    }
    fn collider_id(&self) -> ColliderId {
        ColliderId(self.id)
    }
    fn position(&self) -> Vec3 {
        Vec3::ZERO
    }
    fn stops_beam(&self) -> bool {
        self.stops
    }
    fn receive_damage(&mut self, hit: DamageHit) -> bool {
        assert_eq!(hit.damage_type, DamageType::Plasma);
        self.taken += hit.amount;
        self.hits += 1;
        false
    }
}

/// Spheres of radius 0.5 at the distances `at` ahead, colliders 1, 2, ..., and a wall across at
/// `wall` ahead.
fn world(at: &[Vec3], wall: Option<f32>) -> QueryWorld {
    let mut world = QueryWorld::new();
    if let Some(z) = wall {
        let quad = [
            Vec3::new(-50.0, -50.0, -z),
            Vec3::new(50.0, -50.0, -z),
            Vec3::new(50.0, 50.0, -z),
            Vec3::new(-50.0, 50.0, -z),
        ];
        let mesh = TriMesh::new(&quad, &[0, 1, 2, 0, 2, 3]).unwrap();
        world.set_static(mesh, vec![PhysMaterialId(3); 2]).unwrap();
    }
    world.set_dynamic(
        at.iter()
            .zip(1u64..)
            .map(|(&position, id)| DynamicCollider {
                id: ColliderId(id),
                layers: Layers::ALL,
                shape: Shape::Sphere { radius: 0.5 },
                position,
                material: PhysMaterialId(0),
            })
            .collect(),
    );
    world
}

fn ahead() -> Placement {
    Placement {
        position: Vec3::ZERO,
        orientation: Quat::IDENTITY,
        velocity: Vec3::ZERO,
    }
}

fn shoot(params: &BeamParams, world: &QueryWorld, bodies: &mut [Body]) -> BeamTick {
    let mut targets: Vec<&mut dyn DamageTarget> = bodies
        .iter_mut()
        .map(|b| b as &mut dyn DamageTarget)
        .collect();
    tick(params, ahead(), OWNER_ID, None, 1.0, world, &mut targets)
}

fn z(distance: f32) -> Vec3 {
    Vec3::new(0.0, 0.0, -distance)
}

#[test]
fn a_beam_that_meets_nothing_is_as_long_as_its_range_and_shows_the_miss_there() {
    let tick = shoot(&retail(), &world(&[], None), &mut []);
    assert_eq!(tick.length, 100.0);
    assert!(tick.hits.is_empty());
    assert_eq!(tick.miss_point(), Some(z(100.0)));
    // The miss effect faces back along the beam.
    let facing = tick.miss_rotation() * Vec3::NEG_Z;
    assert!((facing - Vec3::Z).length() < 1e-5, "{facing}");
}

#[test]
fn a_wall_ends_the_beam_and_is_the_hit_there() {
    let tick = shoot(&retail(), &world(&[], Some(20.0)), &mut []);
    assert!((tick.length - 20.0).abs() < 1e-4);
    assert_eq!(tick.hits.len(), 1);
    assert_eq!(tick.hits[0].material, PhysMaterialId(3));
    assert_eq!(tick.miss_point(), None);
}

#[test]
fn the_beam_goes_through_four_bodies_up_to_the_wall_and_damages_each() {
    let spheres: Vec<Vec3> = (1..=6).map(|i| z(i as f32 * 3.0)).collect();
    let w = world(&spheres, Some(40.0));
    let mut bodies: Vec<Body> = (1..=6).map(Body::new).collect();
    let tick = shoot(&retail(), &w, &mut bodies);
    // Four things are damaged; the fifth body is one too many to go on through, so the beam is
    // drawn at its full range.
    assert_eq!(
        bodies.iter().map(|b| b.taken).collect::<Vec<_>>(),
        [14.0, 14.0, 14.0, 14.0, 0.0, 0.0]
    );
    assert_eq!(tick.length, 100.0);

    // With three bodies it goes on to the wall behind them, which is the fourth thing met.
    let w = world(&spheres[..3], Some(40.0));
    let mut bodies: Vec<Body> = (1..=3).map(Body::new).collect();
    let tick = shoot(&retail(), &w, &mut bodies);
    assert!((tick.length - 40.0).abs() < 1e-4, "{}", tick.length);
    assert_eq!(tick.hits.len(), 4);
    assert!(bodies.iter().all(|b| b.hits == 1));
}

#[test]
fn a_thing_that_stops_the_beam_ends_it_but_is_damaged() {
    let w = world(&[z(5.0), z(10.0)], None);
    let mut bodies = [Body::new(1), Body::new(2)];
    bodies[0].stops = true;
    let tick = shoot(&retail(), &w, &mut bodies);
    assert!((tick.length - 4.5).abs() < 1e-4, "{}", tick.length);
    assert_eq!((bodies[0].taken, bodies[1].taken), (14.0, 0.0));
}

#[test]
fn the_range_and_the_radius_are_the_edges() {
    let mut params = retail();
    params.range = 50.0;
    // A sphere of radius 0.5 whose near side is at 49.9, then at 50.2.
    for (distance, met) in [(50.4, true), (50.7, false)] {
        let mut bodies = [Body::new(1)];
        shoot(&params, &world(&[z(distance)], None), &mut bodies);
        assert_eq!(bodies[0].hits == 1, met, "{distance}");
    }
    // To the side: the damaging ray reaches 0.1 further than the sphere's own 0.5.
    for (side, met) in [(0.55, true), (0.65, false)] {
        let at = Vec3::new(side, 0.0, -10.0);
        let mut bodies = [Body::new(1)];
        let tick = shoot(&params, &world(&[at], None), &mut bodies);
        assert_eq!(bodies[0].hits == 1, met, "{side}");
        assert_eq!(tick.length, 50.0, "a graze does not shorten the beam");
    }
}

#[test]
fn a_body_behind_a_wall_is_safe() {
    let mut bodies = [Body::new(1)];
    shoot(&retail(), &world(&[z(30.0)], Some(20.0)), &mut bodies);
    assert_eq!(bodies[0].hits, 0);
}

#[test]
fn the_damage_is_the_file_s_times_the_multiplier_truncated() {
    let params = retail();
    assert_eq!(params.damage_of_a_tick(1.0), 14.0);
    assert_eq!(params.damage_of_a_tick(4.0), 56.0);
    assert_eq!(params.damage_of_a_tick(0.5), 7.0);
}

// ---- the held trigger -------------------------------------------------------------------------

struct Plasma(u32);

impl AmmoSource for Plasma {
    fn can_fire(&self) -> bool {
        self.0 > 0
    }
    fn consume_shot(&mut self) -> bool {
        if self.0 == 0 {
            return false;
        }
        self.0 -= 1;
        true
    }
}

fn timing() -> WeaponTimingParams {
    WeaponTimingParams {
        min_recoil_duration: 0.1,
        spin_up_flag: true,
        spin_up_time: 0.25,
        spin_down_time: 0.75,
        beam: Some(BeamTiming {
            damage_period: 0.05,
            drain_period: 0.1,
        }),
        ..Default::default()
    }
}

/// Hold for `steps` hundredths of a second, returning the steps with a damage tick and the other
/// beam events with their steps.
fn run(
    machine: &mut WeaponMachine,
    ammo: &mut Plasma,
    held: bool,
    steps: u32,
    from: u32,
) -> (Vec<u32>, Vec<(u32, WeaponEvent)>) {
    let mut ticks = Vec::new();
    let mut other = Vec::new();
    for step in from..from + steps {
        for event in machine.step(0.01, held, &timing(), ammo) {
            match event {
                WeaponEvent::Fired { count, .. } => {
                    assert_eq!(count, 1);
                    ticks.push(step);
                }
                WeaponEvent::BeamStarted | WeaponEvent::BeamStopped { .. } => {
                    other.push((step, event));
                }
                _ => {}
            }
        }
    }
    (ticks, other)
}

#[test]
fn a_held_trigger_spins_up_then_ticks_every_twentieth_and_drains_every_tenth() {
    let mut machine = WeaponMachine::new();
    let mut ammo = Plasma(500);
    let (ticks, other) = run(&mut machine, &mut ammo, true, 125, 1);
    assert!((25..=26).contains(&ticks[0]), "{ticks:?}");
    assert_eq!(other, [(ticks[0], WeaponEvent::BeamStarted)]);
    let gaps: Vec<u32> = ticks.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(gaps.iter().all(|g| (5..=6).contains(g)), "{gaps:?}");
    // About a second of beam: one unit every tenth of a second, the first after the first tenth.
    let spent = 500 - ammo.0;
    assert!((8..=10).contains(&spent), "{spent}");

    // The release is seen at the next tick's time: the beam stops, one more unit is drained.
    let before = ammo.0;
    let (more, other) = run(&mut machine, &mut ammo, false, 10, 126);
    assert!(more.is_empty());
    assert!(
        matches!(other.as_slice(), [(s, WeaponEvent::BeamStopped { released: true })] if *s <= 132),
        "{other:?}"
    );
    assert_eq!(ammo.0, before - 1);
    assert_eq!(machine.state(), WeaponState::Idle);
}

#[test]
fn a_trigger_let_go_before_full_speed_starts_no_beam() {
    let mut machine = WeaponMachine::new();
    let mut ammo = Plasma(5);
    let (ticks, other) = run(&mut machine, &mut ammo, true, 20, 1);
    assert!(ticks.is_empty() && other.is_empty());
    let (ticks, other) = run(&mut machine, &mut ammo, false, 10, 21);
    assert!(ticks.is_empty() && other.is_empty());
    assert_eq!((machine.state(), ammo.0), (WeaponState::Idle, 5));
}

#[test]
fn the_beam_ends_without_a_release_when_the_plasma_runs_out() {
    let mut machine = WeaponMachine::new();
    let mut ammo = Plasma(2);
    let (ticks, other) = run(&mut machine, &mut ammo, true, 100, 1);
    assert!(!ticks.is_empty());
    assert_eq!(
        other.last().map(|(_, e)| *e),
        Some(WeaponEvent::BeamStopped { released: false })
    );
    assert_eq!((machine.state(), ammo.0), (WeaponState::CantFire, 0));
    let last = *ticks.last().unwrap();
    assert!(last < 60, "{last}");
}

#[test]
fn putting_the_gun_away_ends_the_beam() {
    let mut machine = WeaponMachine::new();
    let mut ammo = Plasma(100);
    run(&mut machine, &mut ammo, true, 60, 1);
    let events = machine.begin_put_down(&timing(), false);
    assert!(events.contains(&WeaponEvent::BeamStopped { released: false }));
    let (ticks, other) = run(&mut machine, &mut ammo, true, 30, 61);
    assert!(ticks.is_empty() && other.is_empty());
}

fn mounted() -> Option<ss2_vfs::LayeredVfs> {
    let dir = match ss2_testkit::game_data_dir() {
        Ok(dir) => dir,
        Err(why) => {
            eprintln!("SKIPPED: {why}");
            return None;
        }
    };
    Some(ss2_vfs::mount_install(&dir).expect("the real install mounts"))
}

#[test]
fn the_retail_beam_gun_reads_its_numbers_effects_and_timing() {
    let Some(vfs) = mounted() else {
        return;
    };
    for deathmatch in [false, true] {
        let p = load_beam_params(&vfs, deathmatch).unwrap();
        assert_eq!(p.damage, if deathmatch { 7.0 } else { 14.0 });
        assert_eq!(p.range, if deathmatch { 50.0 } else { 100.0 });
        assert!((p.damage_period - 0.05).abs() < 1e-6);
        assert!((p.radius - 0.1).abs() < 1e-6);
        assert!((p.drain_period - 0.1).abs() < 1e-6);
        assert_eq!(p.hit_event, "BeamHit");
        assert_eq!(
            (
                p.start_event.as_str(),
                p.loop_event.as_str(),
                p.stop_event.as_str()
            ),
            ("FireStart", "Fire", "FireStop")
        );
        let miss = p.miss_effect.expect("a miss effect");
        assert!(miss.ends_with("Beam_NoHit.pfx"), "{miss}");
        let data = crate::weapon_data::load_weapon(&vfs, BEAM_GUN, deathmatch).unwrap();
        assert!(data.timing.spin_up_flag);
        assert!((data.timing.spin_up_time - if deathmatch { 0.5 } else { 0.25 }).abs() < 1e-6);
        assert!((data.timing.spin_down_time - if deathmatch { 3.0 } else { 0.75 }).abs() < 1e-6);
        let beam = data.timing.beam.expect("a beam");
        assert!((beam.damage_period - 0.05).abs() < 1e-6);
        assert!((beam.drain_period - 0.1).abs() < 1e-6);
        assert_eq!(data.ammo_kind, Some(crate::weapon_data::AmmoKind::Plasma));
        assert_eq!(data.ammo_cost, 1);
    }
}
