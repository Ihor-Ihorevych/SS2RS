//! The first real scenarios on [`ss2_sim::scenario`] (T09-029b): how long each weapon takes to kill
//! a dummy of our own and what one of its shots takes off, and an enemy walking up to a player.
//!
//! The dummy is not a Kleer of the retail files: it is a puppet with a health of our own choosing
//! and no armour, so that only the weapon's numbers count. Every shot hits with all it has, at
//! point-blank: no scatter, flight time, reload or ammunition. A charging weapon is fired at power 0 (a tap).
//!
//! The made-up weapons run without game data. The table of the shipped weapons needs
//! `SS2_DATA_DIR`: `cargo test -p ss2-game --test weapon_scenarios -- --nocapture` prints it.

use ss2_core::math::Vec3;
use ss2_game::ai::AiProfile;
use ss2_game::enemy_attacks::{EnemyAttackProfile, MeleeAttack};
use ss2_game::entities::{GameplayWorld, PuppetRuntime};
use ss2_game::hitscan_data::load_hitscan_for_weapon;
use ss2_game::play::PLAYER_TARGET;
use ss2_game::projectile::{
    DamageHit, DamageTarget, DamageType, DirectHit, Explosion, apply_explosion,
};
use ss2_game::projectile_data::load_projectile_for_weapon;
use ss2_game::weapon_data::load_weapon;
use ss2_game::weapon_state::recoil_duration;
use ss2_physics::query::QueryWorld;
use ss2_sim::scenario::Scenario;
use ss2_sim::{EntityId, Phase, Record, RecordValue, TickConfig, Transform};

/// Our own number for the dummy, the size of a mid-sized monster.
const DUMMY_HEALTH: u16 = 200;
/// More than the weapon indices there are; an index with no weapon is passed over.
const WEAPON_INDICES: u16 = 24;

/// A puppet of alignment evil with `health`, standing at `at`.
fn puppet(health: u16, at: [f32; 3]) -> (GameplayWorld, EntityId) {
    let record = Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(1, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1))
    .member(
        "SPuppetEntity",
        "en_slHealth",
        RecordValue::Int(health.into()),
    )
    .member(
        "SPuppetEntity",
        "en_slHealthMax",
        RecordValue::Int(health.into()),
    )
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1));
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[record]);
    let id = report.entities[0].1.expect("the puppet spawned");
    (world, id)
}

/// What one shot does.
#[derive(Clone, Copy)]
enum Shot {
    /// Every pellet hits.
    Pellets {
        count: u32,
        damage: f32,
        kind: DamageType,
    },
    /// A projectile that bursts on the dummy: the direct hit and the whole range damage.
    Burst {
        direct: f32,
        area: f32,
        hotspot: f32,
        falloff: f32,
        kind: DamageType,
    },
}

impl Shot {
    fn hit(self, dummy: &mut PuppetRuntime) {
        match self {
            Shot::Pellets {
                count,
                damage,
                kind,
            } => {
                for _ in 0..count {
                    dummy.receive_damage(DamageHit {
                        impulse: None,
                        amount: damage,
                        damage_type: kind,
                        dealer: PLAYER_TARGET,
                        direction: Vec3::ZERO,
                        point: dummy.position,
                    });
                }
            }
            Shot::Burst {
                direct,
                area,
                hotspot,
                falloff,
                kind,
            } => {
                let explosion = Explosion {
                    push: None,
                    position: dummy.position + Vec3::Y,
                    owner: PLAYER_TARGET,
                    direct_hit: Some(DirectHit {
                        target: dummy.target_id(),
                    }),
                    direct_damage: direct,
                    area_damage: area,
                    damage_hotspot: hotspot,
                    damage_falloff: falloff,
                    damage_type: kind,
                    range_damage_owner_multiplier: 1.0,
                    direct_damage_owner_multiplier: 1.0,
                    shooter: 0,
                };
                apply_explosion(&explosion, &QueryWorld::new(), &mut [dummy]);
            }
        }
    }
}

struct Kill {
    seconds: f64,
    shots: u32,
    tick: f64,
}

/// Hold the trigger on a fresh dummy, one shot every `period` seconds from the first tick, until
/// it dies.
fn hold_the_trigger(shot: Shot, period: f32) -> Kill {
    struct Range {
        dummy: PuppetRuntime,
        shots: u32,
    }
    let (world, id) = puppet(DUMMY_HEALTH, [0.0; 3]);
    let dummy = world.puppet(id).expect("the dummy").clone();
    let mut s = Scenario::new(TickConfig::default(), Range { dummy, shots: 0 }).unwrap();
    s.system(Phase::Damage, "trigger", 0, move |r: &mut Range, ctx| {
        // Shot `n` is due `n` periods after the first; counted in ticks so no rounding drifts.
        let due = f64::from(r.shots) * f64::from(period) * f64::from(ctx.tick_hz);
        if r.dummy.alive && ctx.tick as f64 >= due - 1e-3 {
            shot.hit(&mut r.dummy);
            r.shots += 1;
        }
    })
    .unwrap();
    let limit = 120 * 60;
    let ticks = s
        .run_until(limit, |r| !r.dummy.alive)
        .reached()
        .expect("the dummy dies within two minutes");
    Kill {
        seconds: s.seconds_of(ticks),
        shots: s.world().shots,
        tick: s.seconds_of(1),
    }
}

/// What one shot takes off: measured on a dummy too tough to die of it, so nothing caps it.
fn damage_a_shot(shot: Shot) -> f32 {
    const TOUGH: u16 = 10_000;
    let (world, id) = puppet(TOUGH, [0.0; 3]);
    let mut dummy = world.puppet(id).expect("the dummy").clone();
    let before = dummy.health;
    shot.hit(&mut dummy);
    assert!(dummy.alive, "one shot takes more than {TOUGH}");
    before - dummy.health
}

/// The kill took `shots` shots `period` apart, the first in the first tick.
fn assert_paced(name: &str, kill: &Kill, period: f32) {
    let ideal = f64::from(kill.shots - 1) * f64::from(period) + kill.tick;
    assert!(
        (kill.seconds - ideal).abs() <= kill.tick + 1e-6,
        "{name}: {} s for {} shots every {period} s",
        kill.seconds,
        kill.shots
    );
}

#[test]
fn made_up_weapons_kill_the_dummy_in_the_shots_and_time_their_numbers_give() {
    let pellets = |count, damage| Shot::Pellets {
        count,
        damage,
        kind: DamageType::Bullet,
    };
    let rocket = Shot::Burst {
        direct: 60.0,
        area: 60.0,
        hotspot: 4.0,
        falloff: 8.0,
        kind: DamageType::Explosion,
    };
    // Name, shot, period, what a shot takes off, shots to take 200.
    for (name, shot, period, damage, shots) in [
        ("pistol", pellets(1, 10.0), 0.25, 10.0, 20),
        ("shotgun", pellets(8, 10.0), 1.0, 80.0, 3),
        ("launcher", rocket, 0.5, 120.0, 2),
    ] {
        let kill = hold_the_trigger(shot, period);
        assert_eq!(damage_a_shot(shot), damage, "{name}");
        assert_eq!(kill.shots, shots, "{name}");
        assert_paced(name, &kill, period);
    }
}

#[test]
fn every_shipped_weapon_kills_the_dummy_at_its_own_rate() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut table = 0;
    println!("weapon  period  damage/shot  shots  seconds");
    for index in 0..WEAPON_INDICES {
        let shot = if let Ok(class) = load_hitscan_for_weapon(&vfs, index, false) {
            Shot::Pellets {
                count: class.pellets,
                damage: class.damage,
                kind: class.damage_type,
            }
        } else if let Ok(class) = load_projectile_for_weapon(&vfs, index, false) {
            Shot::Burst {
                direct: class.direct_damage.lerp(0.0),
                area: class.area_damage.lerp(0.0),
                hotspot: class.damage_hotspot.lerp(0.0),
                falloff: class.damage_falloff.lerp(0.0),
                kind: class.damage_type,
            }
        } else {
            continue;
        };
        let data = load_weapon(&vfs, index, false).unwrap();
        let period = recoil_duration(&data.timing, 0.0);
        assert!(period > 0.0, "weapon {index}: {period}");
        let kill = hold_the_trigger(shot, period);
        let damage = damage_a_shot(shot);
        println!(
            "{index:>6}  {period:>6.3}  {damage:>11}  {:>5}  {:>7.2}",
            kill.shots, kill.seconds
        );
        assert!(damage > 0.0, "weapon {index}");
        let needed = (f32::from(DUMMY_HEALTH) / damage).ceil() as u32;
        assert_eq!(kill.shots, needed, "weapon {index}");
        // A period under a tick fires once a tick at most.
        if f64::from(period) >= kill.tick {
            assert_paced(&format!("weapon {index}"), &kill, period);
        }
        table += 1;
    }
    assert!(table >= 8, "only {table} weapons read");
}

#[test]
fn an_enemy_walks_up_to_the_player_it_sees() {
    const SPEED: f32 = 4.0;
    const REACH: f32 = 3.0;
    let (mut world, id) = puppet(DUMMY_HEALTH, [0.0; 3]);
    let enemy = world.puppet_mut(id).expect("the enemy");
    enemy.position = Vec3::ZERO;
    enemy.attack = Some(EnemyAttackProfile {
        chase_speed: SPEED,
        melee: Some(MeleeAttack {
            range: REACH,
            damage: 15.0,
        }),
        shoot: None,
        knockout: None,
    });
    let player = Vec3::new(0.0, 0.0, -20.0);
    let mut s = Scenario::new(TickConfig::default(), world).unwrap();
    s.system(Phase::Ai, "think", 0, move |w: &mut GameplayWorld, ctx| {
        w.think_ai(
            &QueryWorld::new(),
            &[player],
            &AiProfile::default(),
            ctx.dt_seconds(),
        );
    })
    .unwrap();
    let away = move |w: &GameplayWorld| {
        w.puppet(id)
            .map_or(f32::MAX, |p| p.position.distance(player))
    };
    s.probe("away", move |w| f64::from(away(w))).unwrap();
    let ticks = s
        .run_until(20 * 60, move |w| away(w) <= REACH)
        .reached()
        .expect("the enemy gets there");
    // No sooner than a walk in a straight line, and it did walk: it was 20 m off.
    let straight = f64::from((20.0 - REACH) / SPEED);
    let taken = s.seconds_of(ticks);
    assert!(
        taken >= straight - 0.05 && taken < straight + 3.0,
        "{taken} s"
    );
    assert!(s.series("away").unwrap().total_rise() < 0.01);
}
