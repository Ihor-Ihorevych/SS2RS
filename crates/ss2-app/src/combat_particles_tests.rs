//! The fight effects on synthetic data (no game files, no device), and offscreen frames of real levels (data and GPU
//! gated; `SS2_FRAMES_OUT` keeps the PNGs).

use std::sync::Arc;

use ss2_core::math::{Mat4, Vec3};
use ss2_format_fx::graph::{GraphHolder, MinMax};
use ss2_format_fx::pfx::{
    BoundingBox, Collision, ColorKey, Effect, Emission, Emitter, EmitterShape, Gradient,
    MachineEffect, ParticleEffect, ParticleKind, ParticleLife, ParticleTexture, RelativePlacement,
    Rendering,
};
use ss2_game::combat_fx::{
    BurningPuppet, CombatFx, DeathBurst, ProjectileBurst, ProjectileContact, ProjectileSource,
    ProjectileView, Surface, SurfaceImpact,
};
use ss2_game::combat_fx_data::{
    BurstEffect, FlameLook, ProjectileVisual, PuppetEffects, SurfaceEffects, Weighted,
};
use ss2_game::projectile::{ProjectileSpawn, ProjectileWorld, TargetId};
use ss2_particles::{ParticleSystem, SystemConfig};
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_sim::EntityId;
use ss2_vfs::MemoryVfs;

use super::*;
use crate::particles_view::EffectFiles;

const FRAME: f32 = 1.0 / 60.0;

fn c(v: f32) -> GraphHolder {
    GraphHolder {
        value: v,
        graph: None,
    }
}

fn mm(a: f32, b: f32) -> MinMax {
    MinMax {
        min: c(a),
        max: c(b),
    }
}

fn placement() -> RelativePlacement {
    RelativePlacement {
        offset: [c(0.0), c(0.0), c(0.0)],
        velocity: [c(0.0), c(0.0), c(0.0)],
        heading: c(0.0),
        pitch: c(0.0),
        banking: c(0.0),
        weight: c(0.0),
    }
}

/// A point emitter on its owner: `rate` still particles a second living `life` seconds, for `duration` seconds
/// (`life_type` 0 once, 1 looping).
pub(crate) fn effect(life_type: u32, duration: f32, rate: f32, life: f32) -> Effect {
    let white = Gradient {
        keys: vec![ColorKey {
            position: 0.0,
            color: 0xFFFF_FFFF,
        }],
    };
    let machine = MachineEffect {
        emission: Emission {
            emitter: Emitter {
                pivot_offset: [c(0.0), c(0.0), c(0.0)],
                launch_dir_override: 3,
                override_ratio: c(0.0),
                shape: EmitterShape::Sphere {
                    heading: mm(0.0, 0.0),
                    pitch: mm(0.0, 0.0),
                    radius: mm(0.0, 0.0),
                },
            },
            emitting_freq: c(rate),
            particle_life: mm(life, life),
            velocity: mm(0.0, 0.0),
            spin: mm(0.0, 0.0),
            birth_size: mm(1.0, 1.0),
            dir_heading: mm(0.0, 0.0),
            dir_pitch: mm(0.0, 0.0),
            member_20: false,
        },
        life: ParticleLife {
            gradient_1: white.clone(),
            gradient_3: white,
            member_14: 0.0,
            member_2: false,
            size_multiplier: c(1.0),
            velocity_multiplier: c(1.0),
            velocity_damping: c(0.0),
            weight: mm(0.0, 0.0),
            spin_multiplier: c(1.0),
            spin_damping: c(0.0),
            h_modifier: c(0.0),
            p_modifier: c(0.0),
            b_modifier: c(0.0),
            rising: c(0.0),
        },
        collision: Collision {
            enabled: false,
            member_2: 0.5,
            member_3: 0.5,
        },
        member_4: 5.0,
        particle_shape: 0,
        member_6: false,
    };
    Effect {
        life_type,
        member_1: duration,
        member_3: 16,
        member_10: 500.0,
        member_11: 1000.0,
        member_21: 0.0,
        bounding_box: BoundingBox {
            min: [-1.0; 3],
            max: [1.0; 3],
        },
        stretch_over_life: c(1.0),
        stretch_over_distance: c(1.0),
        placement: placement(),
        particle_effects: vec![ParticleEffect {
            name: String::new(),
            member_2: true,
            orientation: 1,
            member_8: 0.0,
            texture: ParticleTexture {
                texture: None,
                columns: 1,
                rows: 1,
                animation_rate: 0.0,
                flag: false,
            },
            rendering: Rendering {
                blend: 503,
                member_3: false,
                member_4: 0.0,
                render_order: 0,
            },
            max_particles: 10_000,
            placement: placement(),
            distance_flags: 8,
            member_9: false,
            member_10: false,
            kind: ParticleKind::Machine(Box::new(machine)),
        }],
    }
}

fn one(effect: &str) -> Vec<Weighted> {
    vec![Weighted {
        weight: 1,
        effect: effect.into(),
        scale: 1.0,
    }]
}

struct Bench {
    system: ParticleSystem,
    files: EffectFiles,
    combat: CombatParticles,
    vfs: MemoryVfs,
}

fn rocket() -> ProjectileSource {
    ProjectileSource::of("test/rocket.ep")
}

fn bench() -> Bench {
    let mut files = EffectFiles::new();
    // A burst of 200 particles a second for 0.2 s, a looping trail, a puff and a looping flame.
    for (name, fx) in [
        ("boom.pfx", effect(0, 0.2, 200.0, 0.5)),
        ("trail.pfx", effect(1, 5.0, 60.0, 0.25)),
        ("puff.pfx", effect(0, 0.1, 100.0, 0.2)),
        ("flame.pfx", effect(1, 5.0, 30.0, 0.2)),
    ] {
        files.insert(name.into(), Some(Arc::new(fx)));
    }
    let visual = ProjectileVisual {
        model: "rocket.mdl".into(),
        trail: one("trail.pfx"),
        explosion: one("boom.pfx"),
        stretch: (1.0, 2.0),
        surface_event: String::new(),
        upward: true,
        horizontal: false,
        spin: (Vec3::ZERO, Vec3::ZERO),
    };
    let stone = SurfaceEffects::from_events([("BulletHit", one("puff.pfx"))]);
    let flame = FlameLook {
        effect: "flame.pfx".into(),
        model_effect: None,
        min_size: 1.0,
        max_size: 1.0,
        multiplier: 1.0,
        graph: Vec::new(),
    };
    let mut combat = CombatParticles::with(
        vec![(rocket(), visual)],
        vec![("stone.mat".into(), stone)],
        Some(flame),
    );
    combat.add_puppet(
        "kleer.ep",
        PuppetEffects {
            trails: Vec::new(),
            bubbles: Vec::new(),
            drown: Vec::new(),
            model: "kleer.mdl".into(),
            surface: Some("stone.mat".into()),
            death: vec![BurstEffect {
                alternatives: one("boom.pfx"),
                translation: Vec3::Y,
                rotation: ss2_core::math::Quat::IDENTITY,
                spread: ss2_format_mdl::Spread::Point,
            }],
            top: 2.0,
        },
    );
    Bench {
        system: ParticleSystem::new(SystemConfig::default()),
        files,
        combat,
        vfs: MemoryVfs::new(),
    }
}

impl Bench {
    fn frame(
        &mut self,
        events: Vec<CombatFx>,
        projectiles: Vec<ProjectileView>,
        burning: Vec<BurningPuppet>,
    ) {
        let bones = |p: &BurningPuppet| {
            (0..8)
                .map(|i| {
                    p.transform
                        .transform_point3(Vec3::new(0.0, i as f32 * 0.25, 0.0))
                })
                .collect::<Vec<_>>()
        };
        let fight = Fight {
            events,
            projectiles,
            burning,
            bones: &bones,
        };
        let mut play = Play {
            system: &mut self.system,
            files: &mut self.files,
            vfs: &self.vfs,
        };
        self.combat.update(fight, &mut play);
        self.system.update(FRAME, Vec3::ZERO);
    }

    fn run(&mut self, seconds: f32) {
        for _ in 0..(seconds / FRAME).round() as usize {
            self.frame(Vec::new(), Vec::new(), Vec::new());
        }
    }

    /// The mean place of every live particle.
    fn centre(&mut self) -> Option<Vec3> {
        let mut frame = ss2_render_api::particles::ParticleFrame::default();
        self.system
            .build_frame(&ss2_render_api::Camera::default(), &mut frame);
        let n = frame.vertices.len();
        (n > 0).then(|| {
            frame
                .vertices
                .iter()
                .map(|v| Vec3::from(v.position))
                .sum::<Vec3>()
                / n as f32
        })
    }
}

/// A burst of a rocket flying a world's real flight, as the game notes it.
fn bursts_of_a_real_flight() -> Vec<ProjectileBurst> {
    let mut world = ProjectileWorld::new();
    let class = ss2_game::projectile::ProjectileClass {
        push: None,
        shot_down: Default::default(),
        piercing: Default::default(),
        body: ss2_game::free_body::Surface::DEFAULT,
        source: rocket(),
        falls_under_gravity: false,
        mass: 0.0,
        homing: false,
        add_shooter_velocity: false,
        horizontal_launch: false,
        flying_speed: 30.0,
        life_time: 0.5,
        ignore_launcher_period: 0.0,
        dont_explode_period: 0.0,
        explodes_on_first_touch: true,
        explodes_on_puppets: true,
        direct_damage: ss2_game::projectile::Pair::flat(1.0),
        area_damage: ss2_game::projectile::Pair::flat(0.0),
        damage_hotspot: ss2_game::projectile::Pair::flat(0.0),
        damage_falloff: ss2_game::projectile::Pair::flat(0.0),
        damage_type: ss2_game::projectile::DamageType::Impact,
        range_damage_owner_multiplier: 1.0,
        direct_damage_owner_multiplier: 1.0,
        stop_seeking_distance: 0.0,
        seeking_angular_velocity_deg: 0.0,
        min_power_seeking_ratio: 1.0,
        seek: ss2_game::projectile::SeekParams::default(),
    };
    world.spawn(ProjectileSpawn {
        class,
        position: Vec3::new(0.0, 0.0, -2.0),
        direction: Vec3::NEG_Z,
        launch_velocity: None,
        shooter_velocity: Vec3::ZERO,
        fire_power: 0.0,
        owner: TargetId(1),
        damage_multiplier: 1.0,
        homing_target: None,
        max_bounces: 0,
    });
    let empty = QueryWorld::new();
    for _ in 0..60 {
        world.step(FRAME, &empty, Vec3::ZERO, &[]);
    }
    world.take_bursts()
}

#[test]
fn a_trail_follows_its_projectile_and_ends_with_it_and_the_burst_explodes_once() {
    let mut b = bench();
    let id = bursts_of_a_real_flight()[0].id;
    let view = |z: f32| ProjectileView {
        id,
        source: rocket(),
        position: Vec3::new(0.0, 0.0, z),
        velocity: Vec3::new(0.0, 0.0, -30.0),
        fire_power: 0.0,
        facing: Vec3::NEG_Z,
        age: 0.0,
        homing: false,
        turned: ss2_core::math::Quat::IDENTITY,
        touched_at: None,
    };
    for i in 0..30 {
        b.frame(Vec::new(), vec![view(-5.0 - i as f32 * 0.5)], Vec::new());
    }
    assert_eq!((b.combat.live_trails(), b.system.len()), (1, 1));
    // The particles live 0.25 s: they are along the last 7.5 m of the flight, behind the rocket.
    let centre = b.centre().expect("the trail emits");
    assert!((-19.5..-13.0).contains(&centre.z), "{centre}");
    let burst = ProjectileBurst {
        position: Vec3::new(0.0, 0.0, -20.0),
        ..bursts_of_a_real_flight()[0]
    };
    b.frame(vec![CombatFx::Burst(burst)], Vec::new(), Vec::new());
    assert_eq!(b.combat.live_trails(), 0, "the trail is let go");
    assert_eq!(b.system.len(), 2, "the dying trail and the explosion");
    b.run(0.1);
    assert!(b.system.live_particles() > 5);
    b.run(1.0);
    assert_eq!(b.system.len(), 0, "both are gone");
    assert_eq!(b.combat.one_shot_count(), 0);
}

#[test]
fn a_projectile_that_vanishes_without_a_burst_loses_its_trail_too() {
    let mut b = bench();
    let view = ProjectileView {
        id: bursts_of_a_real_flight()[0].id,
        source: rocket(),
        position: Vec3::new(0.0, 0.0, -5.0),
        velocity: Vec3::NEG_Z,
        fire_power: 1.0,
        facing: Vec3::NEG_Z,
        age: 0.0,
        homing: false,
        turned: ss2_core::math::Quat::IDENTITY,
        touched_at: None,
    };
    b.frame(Vec::new(), vec![view], Vec::new());
    b.run(1.0);
    assert_eq!((b.combat.live_trails(), b.system.len()), (0, 0));
}

#[test]
fn impacts_death_bursts_and_unknown_things() {
    let mut b = bench();
    let impact = |surface| {
        CombatFx::Impact(SurfaceImpact {
            surface,
            point: Vec3::new(1.0, 0.0, -8.0),
            normal: Vec3::Y,
            direction: Vec3::NEG_Y,
        })
    };
    // A material of the level, a puppet's, no material and an unknown projectile file.
    let unknown = ProjectileBurst {
        source: ProjectileSource::of("no/such.ep"),
        contact: Some(ProjectileContact {
            point: Vec3::ZERO,
            normal: Vec3::Y,
            material: PhysMaterialId(1),
            collider: None,
        }),
        ..bursts_of_a_real_flight()[0]
    };
    b.frame(
        vec![
            impact(Surface::World(PhysMaterialId(1))),
            impact(Surface::Puppet("kleer.ep".into())),
            impact(Surface::World(PhysMaterialId(0))),
            impact(Surface::World(PhysMaterialId(9))),
            CombatFx::Burst(unknown),
        ],
        Vec::new(),
        Vec::new(),
    );
    assert_eq!(b.system.len(), 2);
    b.run(1.0);
    assert_eq!(b.system.len(), 0);
    let death = CombatFx::Death(DeathBurst {
        entity: EntityId::default(),
        params_path: "kleer.ep".into(),
        transform: Mat4::from_translation(Vec3::new(3.0, 0.0, -9.0)),
        stretch: 1.0,
        impulse: 0.0,
        up_ratio: 0.0,
        hotspot: 0.0,
        falloff: 0.0,
    });
    b.frame(vec![death], Vec::new(), Vec::new());
    b.run(0.1);
    let centre = b.centre().expect("the burst");
    assert!(
        (centre - Vec3::new(3.0, 1.0, -9.0)).length() < 0.1,
        "{centre}"
    );
    b.run(1.0);
    assert_eq!(b.system.len(), 0, "once");
}

#[test]
fn a_death_burst_with_a_spread_plays_once_at_every_place() {
    let mut b = bench();
    b.combat.add_puppet(
        "long.ep",
        PuppetEffects {
            trails: Vec::new(),
            bubbles: Vec::new(),
            drown: Vec::new(),
            model: "long.mdl".into(),
            surface: None,
            death: vec![BurstEffect {
                alternatives: one("boom.pfx"),
                translation: Vec3::ZERO,
                rotation: ss2_core::math::Quat::IDENTITY,
                spread: ss2_format_mdl::Spread::Line {
                    length: 6.0,
                    radius: 0.0,
                    count: 4,
                },
            }],
            top: 2.0,
        },
    );
    let death = CombatFx::Death(DeathBurst {
        entity: EntityId::default(),
        params_path: "long.ep".into(),
        transform: Mat4::from_translation(Vec3::new(3.0, 0.0, -9.0)),
        stretch: 1.0,
        impulse: 0.0,
        up_ratio: 0.0,
        hotspot: 0.0,
        falloff: 0.0,
    });
    b.frame(vec![death], Vec::new(), Vec::new());
    assert_eq!(b.system.len(), 4, "one burst for each place of the line");
}

#[test]
fn flames_follow_a_burning_puppet_and_end_with_the_fire() {
    let mut b = bench();
    let puppet = |x: f32, flames| BurningPuppet {
        entity: EntityId::default(),
        params_path: Some("kleer.ep".into()),
        transform: Mat4::from_translation(Vec3::new(x, 0.0, -6.0)),
        stretch: 1.0,
        flames,
    };
    let ignite = CombatFx::Ignite {
        entity: EntityId::default(),
        point: Vec3::new(0.0, 1.5, -6.0),
    };
    b.frame(vec![ignite], Vec::new(), vec![puppet(0.0, 2)]);
    assert_eq!((b.combat.live_flames(), b.system.len()), (2, 2));
    for _ in 0..30 {
        b.frame(Vec::new(), Vec::new(), vec![puppet(0.0, 2)]);
    }
    // On the bones nearest the hit (1.5 m and 1.25 or 1.75 m up).
    let centre = b.centre().expect("flames burn");
    assert!(
        (centre.y - 1.4).abs() < 0.3 && centre.x.abs() < 0.1,
        "{centre}"
    );
    // The puppet walks: the flames go with it.
    for _ in 0..30 {
        b.frame(Vec::new(), Vec::new(), vec![puppet(5.0, 2)]);
    }
    assert!((b.centre().unwrap().x - 5.0).abs() < 0.1);
    b.frame(Vec::new(), Vec::new(), vec![puppet(5.0, 1)]);
    assert_eq!(b.combat.live_flames(), 1, "one went out");
    b.run(1.0);
    assert_eq!(
        (b.combat.live_flames(), b.system.len()),
        (0, 0),
        "the fire is out"
    );
}

#[test]
fn a_storm_of_explosions_stays_within_the_limits() {
    let mut b = bench();
    b.files.insert(
        "boom.pfx".into(),
        Some(Arc::new(effect(1, 5.0, 4_000.0, 2.0))),
    );
    let one = bursts_of_a_real_flight()[0];
    for _ in 0..40 {
        let events = (0..40).map(|_| CombatFx::Burst(one)).collect();
        b.frame(events, Vec::new(), Vec::new());
        assert!(b.combat.one_shot_count() <= MAX_ONE_SHOTS);
        assert!(b.system.len() <= MAX_ONE_SHOTS);
        assert!(b.system.live_particles() <= SystemConfig::default().budget);
    }
    assert!(b.system.live_particles() > 1_000);
}

#[test]
fn a_wading_step_splashes_the_shallow_water_and_a_diver_s_bubbles_rise_at_the_eye() {
    let mut b = bench();
    let water = SurfaceEffects::from_events([("Step", one("puff.pfx"))]);
    b.combat
        .surfaces
        .insert(SHALLOW_WATER_MATERIAL.to_ascii_lowercase(), Some(water));
    b.combat.bubbles = one("trail.pfx");
    let at = Vec3::new(3.0, 0.5, -2.0);
    b.frame(
        vec![CombatFx::Wade {
            point: at,
            stretch: 1.0,
        }],
        Vec::new(),
        Vec::new(),
    );
    b.run(0.05);
    assert_eq!(b.combat.one_shot_count(), 1);
    let centre = b.centre().expect("the splash");
    assert!(centre.distance(at) < 0.5, "{centre}");

    let mut b = bench();
    b.combat.bubbles = one("puff.pfx");
    let eye = Vec3::new(-1.0, 4.0, 2.0);
    let bubbles = CombatFx::Bubbles {
        position: eye,
        rotation: ss2_core::math::Quat::IDENTITY,
    };
    b.frame(vec![bubbles], Vec::new(), Vec::new());
    b.run(0.05);
    assert_eq!(b.combat.one_shot_count(), 1);
    let centre = b.centre().expect("the bubbles");
    assert!(centre.distance(eye) < 0.5, "{centre}");
}

#[test]
fn a_prop_splash_plays_the_props_splash_file_at_the_surface() {
    let mut b = bench();
    b.files.insert(
        "content/serioussam2/effects/props/propsplash.pfx".into(),
        Some(Arc::new(effect(0, 0.1, 100.0, 0.2))),
    );
    let at = Vec3::new(-4.0, 1.0, 7.0);
    b.frame(
        vec![CombatFx::PropSplash {
            point: at,
            stretch: 1.1,
        }],
        Vec::new(),
        Vec::new(),
    );
    b.run(0.05);
    assert_eq!(b.combat.one_shot_count(), 1);
    let centre = b.centre().expect("the splash");
    assert!(centre.distance(at) < 0.5, "{centre}");
}

#[test]
fn a_foot_on_the_ground_raises_the_step_effect_of_the_material_under_it() {
    let mut b = bench();
    let step = |material: u16, point: Vec3| CombatFx::Step {
        impact: SurfaceImpact {
            surface: Surface::World(PhysMaterialId(material)),
            point,
            normal: Vec3::Y,
            direction: Vec3::NEG_Y,
        },
        stretch: 1.5,
    };
    // The stone of the bench has no `Step` event: a step on it raises nothing, and nor does one on no material.
    b.frame(
        vec![step(1, Vec3::ZERO), step(0, Vec3::ZERO)],
        Vec::new(),
        Vec::new(),
    );
    assert_eq!(b.combat.one_shot_count(), 0);

    let stone = SurfaceEffects::from_events([("Step", one("puff.pfx"))]);
    b.combat.surfaces.insert("stone.mat".into(), Some(stone));
    let at = Vec3::new(-6.0, 2.0, 4.0);
    b.frame(
        vec![step(1, at), step(0, at), step(9, at)],
        Vec::new(),
        Vec::new(),
    );
    b.run(0.05);
    assert_eq!(b.combat.one_shot_count(), 1, "only the known material");
    let centre = b.centre().expect("the puff of dust");
    assert!(centre.distance(at) < 0.5, "{centre}");
}

#[test]
fn a_puppet_s_bubbles_are_its_own_model_s() {
    let mut b = bench();
    b.combat.add_puppet(
        "dino.ep",
        PuppetEffects {
            trails: Vec::new(),
            bubbles: one("puff.pfx"),
            drown: Vec::new(),
            model: "dino.mdl".into(),
            surface: None,
            death: Vec::new(),
            top: 2.0,
        },
    );
    let water = |drown| {
        CombatFx::PuppetWater(ss2_game::combat_fx::PuppetWater {
            params_path: "dino.ep".into(),
            drown,
            position: Vec3::Y,
            rotation: ss2_core::math::Quat::IDENTITY,
        })
    };
    b.frame(vec![water(true)], Vec::new(), Vec::new());
    assert_eq!(b.combat.one_shot_count(), 0, "its model has no Drown");
    b.frame(vec![water(false)], Vec::new(), Vec::new());
    assert_eq!(b.combat.one_shot_count(), 1);
}

/// T09-828: a burst breaks the projectile's model where it burst.
#[test]
fn a_burst_breaks_the_projectile_s_model() {
    let burst = bursts_of_a_real_flight()[0];
    let visual = ProjectileVisual {
        model: "comet.mdl".into(),
        trail: Vec::new(),
        explosion: Vec::new(),
        stretch: (2.0, 2.0),
        surface_event: String::new(),
        upward: false,
        horizontal: false,
        spin: (Vec3::ZERO, Vec3::ZERO),
    };
    let combat = CombatParticles::with(vec![(burst.source, visual)], Vec::new(), None);
    let flew = Vec3::new(0.0, 0.0, -30.0);
    let broke = combat.projectile_breaks(&[CombatFx::Burst(burst)], &|_| flew);
    assert_eq!(broke[0].velocity, flew);
    assert_eq!(broke.len(), 1);
    assert_eq!(
        (broke[0].model.as_str(), broke[0].stretch),
        ("comet.mdl", 2.0)
    );
    assert_eq!(broke[0].position, burst.position);
}

/// T03-109: what a piece trails as it flies is read with what breaks, not in the frame the first piece flies.
#[test]
fn the_smoke_behind_a_piece_is_read_with_what_breaks() {
    use ss2_format_mdl::{DestructionConfig, DestructionDebris, Spread, WeightedDebris};
    let piece = WeightedDebris {
        weight: 1,
        model: "lid.mdl".into(),
        stretch: [1.0; 2],
        speed: [1.0; 2],
        direction: Vec3::Y,
        fixed_direction: false,
        disturbance: [[0.0; 2]; 3],
        spin: [0.0; 2],
        life: [1.0; 2],
        trail: Some("Black_Smoke.pfx".into()),
        toughness: 0,
        explode_on_timer: false,
        collision: 0,
    };
    let config = DestructionConfig {
        platform_mask: u32::MAX,
        particles: Vec::new(),
        sounds: Vec::new(),
        debris: vec![DestructionDebris {
            alternatives: vec![piece],
            translation: Vec3::ZERO,
            rotation: ss2_core::math::Quat::IDENTITY,
            bone: String::new(),
            spread: Spread::Point,
            transfer_velocity: true,
        }],
        shakers: Vec::new(),
    };
    let mut b = bench();
    b.combat
        .prepare_break(&b.vfs, "Computer.mdl", Some(&config), &mut b.files);
    assert!(b.files.contains_key("black_smoke.pfx"));
}

/// T04-175: behind the bones a palette has the weights of the model's shapes (T04-166), which are no places: a flame or a
/// shadow that took them for bones stood at the body's feet, up to a metre to their side.
#[test]
fn the_points_of_a_body_are_its_bones_and_not_its_shapes() {
    use ss2_render_api::skinning::{BoneTransform, SkeletonBone, SkeletonData};
    let bone = |id| SkeletonBone {
        id,
        parent: None,
        rest: BoneTransform::IDENTITY,
        inverse_bind: Mat4::IDENTITY,
    };
    let skeleton = SkeletonData::new(vec![bone(0), bone(1)])
        .and_then(|s| s.with_channels(["morph.Blink"]))
        .unwrap();
    let at = |x, y| Mat4::from_translation(Vec3::new(x, y, 0.0));
    let palette = [at(0.0, 1.0), at(0.0, 2.0), at(1.0, 0.0)];
    assert_eq!(palette.len(), skeleton.pose_len());
    let points = bone_points(at(5.0, 0.0), &skeleton, &palette);
    assert_eq!(points, [Vec3::new(5.0, 1.0, 0.0), Vec3::new(5.0, 2.0, 0.0)]);
}
