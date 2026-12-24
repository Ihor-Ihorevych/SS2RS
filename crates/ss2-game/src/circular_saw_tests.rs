//! Unit tests (pure) and data-gated tests (`ss2_testkit::require_game_data!()`, skip cleanly
//! without `SS2_DATA_DIR`) of the circular saw.

use super::*;
use crate::weapon_state::{UnlimitedAmmo, WeaponEvent, WeaponMachine, WeaponState};
use ss2_physics::query::{DynamicCollider, QueryWorld, Shape};
use ss2_physics::spatial::{Layers, TriMesh};

const OWNER: TargetId = TargetId(0);

/// The retail numbers, written out for the pure tests.
fn retail() -> SawParams {
    SawParams {
        range: 3.0,
        wide: 2.0,
        impulse: 1.0,
        damage_per_second: CUTTING_DAMAGE_PER_SECOND,
        sounds: SawSoundFiles::default(),
    }
}

struct Body {
    id: u64,
    health: f32,
    hits: Vec<DamageHit>,
}

impl Body {
    fn new(id: u64, health: f32) -> Self {
        Self {
            id,
            health,
            hits: Vec::new(),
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
    fn receive_damage(&mut self, hit: DamageHit) -> bool {
        if self.health <= 0.0 {
            return false;
        }
        self.health -= hit.amount;
        self.hits.push(hit);
        self.health <= 0.0
    }
}

/// A world with a box of half size `half` at each of `at`, colliders 1, 2, ...
fn world(boxes: &[(Vec3, Vec3)]) -> QueryWorld {
    let mut world = QueryWorld::new();
    world.set_dynamic(
        boxes
            .iter()
            .zip(1u64..)
            .map(|(&(position, half_extents), id)| DynamicCollider {
                id: ColliderId(id),
                layers: Layers::ALL,
                shape: Shape::Box { half_extents },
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

fn cut_once(world: &QueryWorld, bodies: &mut [Body]) -> SawCut {
    let mut targets: Vec<&mut dyn DamageTarget> = bodies
        .iter_mut()
        .map(|b| b as &mut dyn DamageTarget)
        .collect();
    cut(&retail(), ahead(), OWNER, None, 1.0, world, &mut targets)
}

#[test]
fn the_cut_aims_three_rays_at_a_line_three_ahead_and_two_to_each_side() {
    let [middle, left, right] = cut_points(Vec3::ZERO, Quat::IDENTITY, 3.0, 2.0);
    assert_eq!(middle, Vec3::new(0.0, 0.0, -3.0));
    assert_eq!(left, Vec3::new(-2.0, 0.0, -3.0));
    assert_eq!(right, Vec3::new(2.0, 0.0, -3.0));
    // The volume turns with the view: looking along +X, left is -Z.
    let turned = Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2);
    let [middle, left, _] = cut_points(Vec3::ONE, turned, 3.0, 2.0);
    assert!(
        (middle - Vec3::new(4.0, 1.0, 1.0)).length() < 1e-5,
        "{middle}"
    );
    assert!((left - Vec3::new(4.0, 1.0, -1.0)).length() < 1e-5, "{left}");
}

#[test]
fn a_ray_does_200_a_second_in_cuts_of_ten_400_in_deathmatch() {
    let mut params = retail();
    assert_eq!(params.damage_of_a_ray(1.0), 10.0);
    assert_eq!(params.damage_of_a_ray(4.0), 40.0, "serious damage");
    assert_eq!(params.damage_of_a_ray(0.99), 9.0, "truncated");
    params.damage_per_second = CUTTING_DAMAGE_PER_SECOND_DEATHMATCH;
    assert_eq!(params.damage_of_a_ray(1.0), 20.0);
}

#[test]
fn a_body_in_the_middle_ray_only_takes_one_ray_s_damage_with_the_push_along_it() {
    // 2.5 ahead and half a metre across: the side rays pass 1.67 away.
    let w = world(&[(Vec3::new(0.0, 0.0, -2.5), Vec3::splat(0.25))]);
    let mut bodies = [Body::new(1, 100.0)];
    let cut = cut_once(&w, &mut bodies);
    assert_eq!(cut.hits.len(), 1);
    let hit = cut.middle().expect("the middle ray");
    assert_eq!(hit.target, Some(TargetId(1)));
    assert!((hit.point.z - -2.25).abs() < 1e-4, "{hit:?}");
    assert_eq!(hit.impulse, Vec3::NEG_Z, "cswp_fCuttingForceImpulse 1");
    assert_eq!(bodies[0].health, 90.0);
    assert_eq!(bodies[0].hits[0].damage_type, DamageType::Cutting);
    assert_eq!(
        bodies[0].hits[0].impulse,
        Some(Vec3::NEG_Z),
        "the body takes it"
    );
    assert_eq!(bodies[0].hits[0].dealer, OWNER);
}

#[test]
fn a_body_up_close_meets_all_three_rays_and_takes_three_times_the_damage() {
    let w = world(&[(Vec3::new(0.0, 0.0, -0.8), Vec3::new(0.7, 0.9, 0.2))]);
    let mut bodies = [Body::new(1, 100.0)];
    let cut = cut_once(&w, &mut bodies);
    assert_eq!(
        cut.hits.iter().map(|h| h.ray).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert_eq!(bodies[0].health, 70.0);
}

#[test]
fn the_volume_ends_at_the_range_ahead_and_along_the_side_rays() {
    let half = Vec3::splat(0.05);
    for (at, met) in [
        // The middle ray ends at 3.
        (Vec3::new(0.0, 0.0, -3.0), true),
        (Vec3::new(0.0, 0.0, -3.1), false),
        // The side rays end at (±2, 0, -3), 3.6 away: far to the side is still cut there.
        (Vec3::new(-1.95, 0.0, -2.925), true),
        (Vec3::new(1.95, 0.0, -2.925), true),
        (Vec3::new(2.1, 0.0, -3.15), false),
        // Between the rays, and above or below their plane, nothing is cut: they are thin rays.
        (Vec3::new(0.8, 0.0, -2.5), false),
        (Vec3::new(0.0, 0.2, -2.0), false),
        (Vec3::new(0.0, 0.0, 1.0), false),
    ] {
        let w = world(&[(at, half)]);
        let mut bodies = [Body::new(1, 100.0)];
        cut_once(&w, &mut bodies);
        assert_eq!(!bodies[0].hits.is_empty(), met, "a body at {at}");
    }
}

#[test]
fn the_nearer_of_two_bodies_on_a_ray_takes_the_cut() {
    let half = Vec3::splat(0.1);
    let w = world(&[
        (Vec3::new(0.0, 0.0, -2.0), half),
        (Vec3::new(0.0, 0.0, -1.0), half),
    ]);
    let mut bodies = [Body::new(1, 100.0), Body::new(2, 100.0)];
    cut_once(&w, &mut bodies);
    assert!(bodies[0].hits.is_empty());
    assert_eq!(bodies[1].health, 90.0);
}

#[test]
fn a_killing_ray_is_reported_once() {
    let w = world(&[(Vec3::new(0.0, 0.0, -0.8), Vec3::new(0.7, 0.9, 0.2))]);
    let mut bodies = [Body::new(1, 15.0)];
    let cut = cut_once(&w, &mut bodies);
    assert_eq!(cut.hits.iter().filter(|h| h.killed).count(), 1);
}

#[test]
fn a_wall_is_met_without_damage() {
    let quad = vec![
        Vec3::new(-5.0, -5.0, -2.0),
        Vec3::new(5.0, -5.0, -2.0),
        Vec3::new(5.0, 5.0, -2.0),
        Vec3::new(-5.0, 5.0, -2.0),
    ];
    let mesh = TriMesh::new(&quad, &[0, 1, 2, 0, 2, 3]).unwrap();
    let mut w = QueryWorld::new();
    w.set_static(mesh, vec![PhysMaterialId(7); 2]).unwrap();
    let cut = cut_once(&w, &mut []);
    assert_eq!(cut.hits.len(), 3, "all three rays cross the wall");
    let middle = cut.middle().unwrap();
    assert_eq!(middle.target, None);
    assert_eq!(middle.collider, None);
    assert_eq!(middle.material, PhysMaterialId(7));
}

#[test]
fn the_view_shakes_harder_when_the_middle_ray_meets_something_and_stops_after_the_cutting() {
    let mut shake = SawShake::default();
    assert_eq!(shake.offset(0.3), Vec2::ZERO);
    let mut peak = |cut: &SawCut| {
        shake.note(cut);
        (0..1000)
            .map(|i| shake.offset(f64::from(i) * 0.001).x.abs())
            .fold(0.0f32, f32::max)
    };
    let free = peak(&SawCut::default());
    assert!((free - 0.2 * 0.03).abs() < 1e-5, "{free}");
    let w = world(&[(Vec3::new(0.0, 0.0, -1.0), Vec3::splat(0.2))]);
    let contact = peak(&cut_once(&w, &mut [Body::new(1, 100.0)]));
    assert!((contact - 0.85 * 0.03).abs() < 1e-5, "{contact}");
    shake.advance(CUT_PERIOD);
    assert!(shake.offset(0.027) != Vec2::ZERO, "still cutting");
    shake.advance(0.2);
    assert_eq!(shake.offset(0.027), Vec2::ZERO);
}

/// Hold the trigger on the saw's own timing at 100 steps a second: nothing for the 0.6 s of the
/// spin-up, then a cut every 0.05 s (strictly later, so every sixth step here), no ammunition and
/// no recoil state; letting go goes straight back to idle.
#[test]
fn a_held_trigger_spins_up_then_cuts_until_it_is_let_go() {
    let timing = crate::weapon_state::WeaponTimingParams {
        min_recoil_duration: CUT_PERIOD,
        max_recoil_duration: CUT_PERIOD,
        spin_up_flag: true,
        spin_up_time: 0.6,
        spin_down_time: 0.8,
        ..Default::default()
    };
    let mut machine = WeaponMachine::new();
    let mut ammo = UnlimitedAmmo;
    let mut cuts = Vec::new();
    for step in 1..=200u32 {
        for event in machine.step(0.01, true, &timing, &mut ammo) {
            if let WeaponEvent::Fired { count, .. } = event {
                assert_eq!(count, 1);
                cuts.push(step);
            }
        }
    }
    assert!(
        (60..=61).contains(&cuts[0]),
        "first cut at step {}",
        cuts[0]
    );
    let gaps: Vec<u32> = cuts.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(gaps.iter().all(|g| (5..=6).contains(g)), "{gaps:?}");
    assert_eq!(machine.state(), WeaponState::SpinFiring);
    assert_eq!(machine.spin_ratio(&timing), 1.0);

    machine.step(0.01, false, &timing, &mut ammo);
    assert_eq!(machine.state(), WeaponState::Idle);
    // 0.4 s after the release half the speed is left (0.8 s down), and spinning up again takes
    // half the 0.6 s.
    for _ in 0..39 {
        machine.step(0.01, false, &timing, &mut ammo);
    }
    let left = machine.spin_ratio(&timing);
    assert!((left - 0.5).abs() < 0.02, "{left}");
    let mut steps = 0;
    while !machine
        .step(0.01, true, &timing, &mut ammo)
        .iter()
        .any(|e| matches!(e, WeaponEvent::Fired { .. }))
    {
        steps += 1;
        assert!(steps < 100, "never cut again");
    }
    assert!((29..=32).contains(&steps), "cut again after {steps} steps");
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
fn the_retail_saw_reads_its_volume_its_sounds_and_its_timing() {
    let Some(vfs) = mounted() else {
        return;
    };
    for deathmatch in [false, true] {
        let p = load_saw_params(&vfs, deathmatch).unwrap();
        assert_eq!((p.range, p.wide, p.impulse), (3.0, 2.0, 1.0));
        assert_eq!(p.damage_of_a_ray(1.0), if deathmatch { 20.0 } else { 10.0 });
        let s = &p.sounds;
        for (file, name) in [
            (&s.engine_start, "Saw_Start.wav"),
            (&s.engine_loop, "Saw_Engine.wav"),
            (&s.engine_stop, "Saw_Stop.wav"),
            (&s.cutting_start, "Saw_CutStart01.wav"),
            (&s.cutting_loop, "Saw_CutLoop01.wav"),
            (&s.cutting_stop, "Saw_CutEnd01.wav"),
        ] {
            let file = file.as_deref().expect(name);
            assert!(file.ends_with(name), "{file}");
            assert!(vfs.read(&VfsPath::new(file).unwrap()).is_ok(), "{file}");
        }
        let data = crate::weapon_data::load_weapon(&vfs, CIRCULAR_SAW, deathmatch).unwrap();
        assert!(data.timing.spin_up_flag);
        assert!((data.timing.spin_up_time - 0.6).abs() < 1e-6);
        assert!((data.timing.spin_down_time - 0.8).abs() < 1e-6);
        assert_eq!(
            crate::weapon_state::recoil_duration(&data.timing, 0.0),
            CUT_PERIOD
        );
        assert_eq!(data.ammo_kind, None);
    }
}

#[test]
fn the_retail_blades_fly_at_100_and_hit_for_50() {
    let Some(vfs) = mounted() else {
        return;
    };
    for deathmatch in [false, true] {
        let class = load_blades_projectile(&vfs, deathmatch).unwrap();
        assert_eq!(class.flying_speed, 100.0);
        assert_eq!(class.direct_damage.at_zero, 50.0);
        assert_eq!(class.area_damage.at_zero, 0.0);
        assert_eq!(class.damage_type, DamageType::Impact);
        assert_eq!(class.life_time, 5.0);

        // In flight: 100 a second straight on, then 50 direct damage to what it touches.
        let mut projectiles = ProjectileWorld::new();
        throw_blade(class, ahead(), OWNER, 1.0, &mut projectiles);
        let open = QueryWorld::new();
        let mut gravity_free = Vec::new();
        for _ in 0..10 {
            gravity_free.extend(projectiles.step(0.01, &open, Vec3::new(0.0, -20.0, 0.0), &[]));
        }
        assert!(gravity_free.is_empty());
        let w = world(&[(Vec3::new(0.0, 0.0, -30.0), Vec3::splat(1.0))]);
        let mut body = Body::new(1, 100.0);
        let mut burst = Vec::new();
        for step in 0..50 {
            let refs: [&dyn DamageTarget; 1] = [&body];
            burst = projectiles.step(0.01, &w, Vec3::ZERO, &refs);
            if !burst.is_empty() {
                // 10 m flown, 19 to go at 100 a second.
                assert!((17..=20).contains(&step), "burst at step {step}");
                break;
            }
        }
        let mut targets: [&mut dyn DamageTarget; 1] = [&mut body];
        crate::projectile::apply_explosion(&burst[0], &w, &mut targets);
        assert_eq!(body.health, 50.0);
    }
}
