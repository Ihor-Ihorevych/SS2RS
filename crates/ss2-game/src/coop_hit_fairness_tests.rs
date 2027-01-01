//! Hit fairness of the host's rewound shots (T08-064), without game data.
//!
//! The chain of a client shot is modelled with the real parts: the host keeps [`LagHistory`], the
//! client draws the puppet with [`RemoteInterpolator`] at the render time its link derives (newest
//! snapshot, plus the time since it arrived, minus the interpolation delay), aims at what it shows,
//! stamps the shot with that time as the `view_tick` (as `coop_app` does) and the host judges it
//! against `LagHistory::at`. The two directions are `NetSim` links of 100 ms round trip and 1 % loss.

use std::time::Instant;

use ss2_net::netsim::{LinkConfig, NetSim};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{
    ColliderId, DynamicCollider, PhysMaterialId, QueryFilter, QueryWorld, Shape, SpatialQuery,
};
use ss2_physics::spatial::Layers;

use super::*;

const INTERPOLATION_DELAY_US: u64 = 100_000;
const SPEED: f32 = 5.0;
const RADIUS: f32 = 0.4;

fn body(id: u64, x: f32, z: f32) -> DynamicCollider {
    DynamicCollider {
        id: ColliderId(id),
        layers: Layers::ALL,
        shape: Shape::Sphere { radius: RADIUS },
        position: Vec3::new(x, 0.0, z),
        material: PhysMaterialId(0),
    }
}

/// Whether a ray from the origin to `aim` meets any of `colliders`.
fn cast(colliders: &[DynamicCollider], aim: Vec3) -> bool {
    let mut world = QueryWorld::new();
    world.set_dynamic(colliders.to_vec());
    Ray::new(Vec3::ZERO, aim)
        .and_then(|ray| world.raycast(&ray, 1000.0, &QueryFilter::default()))
        .is_some()
}

fn pose(x: f32) -> BodyPose {
    BodyPose::of(
        Vec3::new(x, 0.0, -20.0),
        &Mat4::from_translation(Vec3::new(x, 0.0, -20.0)),
    )
}

/// Where the puppet is at host tick `tick`: a lap of 40 m at a constant speed, then back to the start.
fn puppet_x(tick: u32) -> f32 {
    -20.0 + (SPEED * tick as f32 / TICK_HZ as f32) % 40.0
}

/// A shot on the wire: the tick the client looked at and the two points it aimed at.
#[derive(Clone)]
struct Shot {
    view_tick: u32,
    on_target: Vec3,
    behind: Vec3,
}

/// A past of loose colliders alone, and all that is in one.
fn past_of(colliders: Vec<DynamicCollider>) -> Past {
    Past::new(colliders, Vec::new())
}

fn all_of(past: &Past) -> Vec<DynamicCollider> {
    past.bodies().to_vec()
}

#[test]
fn a_shot_that_hits_on_the_client_hits_on_the_host_at_100_ms_ping() {
    let link = LinkConfig {
        latency_us: 50_000,
        loss_ppm: 10_000,
        ..LinkConfig::default()
    };
    let mut down = NetSim::<(u32, f32)>::new(link.clone(), 11);
    let mut up = NetSim::<Shot>::new(link, 12);
    let mut lag = LagHistory::default();
    let mut shown = RemoteInterpolator::<u64, BodyPose>::default();
    let mut last_snapshot: Option<(u32, u64)> = None;
    let (mut sent, mut on, mut behind, mut live_on) = (0u32, 0u32, 0u32, 0u32);
    let mut arrived = 0u32;
    let mut tick = 0u32;
    while sent < 200 || up.in_flight() > 0 {
        tick += 1;
        let now = tick_time_us(tick);
        // The host: where the puppet is, remembered, and the shots that arrived.
        lag.record(tick, past_of(vec![body(1, puppet_x(tick), -20.0)]));
        for (_, shot) in up.poll(now) {
            arrived += 1;
            let past = lag.at(tick, shot.view_tick).map(all_of);
            let live = lag
                .at(tick, 0)
                .is_none()
                .then(|| vec![body(1, puppet_x(tick), -20.0)]);
            on += u32::from(cast(past.as_deref().unwrap_or(&[]), shot.on_target));
            behind += u32::from(cast(past.as_deref().unwrap_or(&[]), shot.behind));
            live_on += u32::from(cast(live.as_deref().unwrap_or(&[]), shot.on_target));
        }
        if tick.is_multiple_of(2) {
            down.send(now, (tick, puppet_x(tick)), 64);
        }
        // The client: the snapshots that arrived, then one frame.
        for (at, (t, x)) in down.poll(now) {
            shown.push_some(t, &[(1, pose(x))], &[]);
            if last_snapshot.is_none_or(|(newest, _)| t > newest) {
                last_snapshot = Some((t, at));
            }
        }
        let Some((newest, at)) = last_snapshot else {
            continue;
        };
        let render =
            (tick_time_us(newest) + now.saturating_sub(at)).saturating_sub(INTERPOLATION_DELAY_US);
        let Some(shown_at) = shown.placement(1, render) else {
            continue;
        };
        let live_x = puppet_x(tick);
        let calm =
            (-15.0..=15.0).contains(&live_x) && (-15.0..=15.0).contains(&shown_at.position.x);
        if tick > 120 && tick.is_multiple_of(20) && sent < 200 && calm {
            sent += 1;
            let view_tick = tick_at_us(render);
            let aim = shown_at.position;
            up.send(
                now,
                Shot {
                    view_tick,
                    on_target: aim,
                    behind: aim - Vec3::new(1.0, 0.0, 0.0),
                },
                32,
            );
        }
        assert!(tick < 100_000, "the scripted client never got to fire");
    }
    let pct = |n: u32| 100.0 * n as f32 / arrived as f32;
    println!(
        "hit fairness: {sent} shots, {arrived} arrived (1 % loss each way); hits: rewound {:.1} %, \
         1 m behind {:.1} %, live world (no rewind) {:.1} %",
        pct(on),
        pct(behind),
        pct(live_on)
    );
    assert!(arrived >= 190, "{arrived}");
    assert!(
        pct(on) >= 95.0,
        "{:.1} % of the shots aimed at the puppet hit",
        pct(on)
    );
    assert!(
        pct(behind) < 5.0,
        "{:.1} % of the shots 1 m behind hit",
        pct(behind)
    );
    assert!(
        pct(live_on) < 50.0,
        "the control must show the rewind matters: {:.1} %",
        pct(live_on)
    );
}

#[test]
fn a_hostile_view_tick_gains_nothing() {
    let mut lag = LagHistory::default();
    let now = 3 * MAX_REWIND_TICKS;
    for tick in 1..=now {
        lag.record(tick, past_of(vec![body(1, puppet_x(tick), -20.0)]));
    }
    let hits = |view_tick: u32, aimed_at_tick: u32| {
        let colliders = lag
            .at(now, view_tick)
            .map_or_else(|| vec![body(1, puppet_x(now), -20.0)], all_of);
        cast(&colliders, Vec3::new(puppet_x(aimed_at_tick), 0.0, -20.0))
    };
    // An honest 150 ms old view is believed; so is the limit.
    assert!(hits(now - 9, now - 9));
    assert!(hits(now - MAX_REWIND_TICKS, now - MAX_REWIND_TICKS));
    // Nothing older is: 1 s back, tick 0, the far future, `u32::MAX` all fall back to the limit or to now.
    for view_tick in [1, 0, now, now + 1, u32::MAX, u32::MAX - 1, 1 << 31] {
        assert!(
            !hits(view_tick, now - 2 * MAX_REWIND_TICKS),
            "view tick {view_tick} rewound too far"
        );
    }
    // The future or `0` is the live world: aiming at where the puppet is now hits, nothing else does.
    for view_tick in [0, u32::MAX, now + 5] {
        assert!(hits(view_tick, now));
        assert!(!hits(view_tick, now - MAX_REWIND_TICKS));
    }
}

#[test]
fn a_thousand_rewound_casts_with_four_seats_and_a_hundred_puppets_are_cheap() {
    let mut lag = LagHistory::default();
    for tick in 1..=LAG_HISTORY as u32 {
        let puppets = (0..100u64)
            .map(|i| {
                body(
                    i,
                    (i % 10) as f32 * 3.0 + tick as f32 * 0.08,
                    -10.0 - (i / 10) as f32 * 3.0,
                )
            })
            .collect();
        lag.record(tick, past_of(puppets));
    }
    let now = LAG_HISTORY as u32 + 1;
    let started = Instant::now();
    let mut hit = 0;
    for seat in 0..4u32 {
        for shot in 0..250u32 {
            // What `with_rewound_world` does around a seat's shot: copy the past, cast in it.
            let view_tick = now - 1 - (shot % 12);
            let colliders = lag.at(now, view_tick).map(all_of).unwrap();
            let aim = Vec3::new((shot % 30) as f32, 0.0, -10.0 - seat as f32);
            hit += u32::from(cast(&colliders, aim));
        }
    }
    let spent = started.elapsed();
    println!(
        "1000 rewound casts (4 seats, 100 puppets): {spent:?} in total, {:?} per cast ({hit} hits)",
        spent / 1000
    );
    assert!(spent.as_millis() < 5_000, "{spent:?}");
}

// ---------------------------------------------------------------------------------------------
// T08-066: the missiles of a remote seat.
// ---------------------------------------------------------------------------------------------

mod missiles {
    use super::*;
    use crate::projectile::{
        DamageHit, DamageTarget, DamageType, Pair, ProjectileClass, ProjectileSpawn,
        ProjectileWorld, SeekParams, TargetId,
    };

    const ROCKET_SPEED: f32 = 30.0;
    /// The ticks between what the shooter's screen shows and the host's now: 50 ms up the link,
    /// 50 ms down, 100 ms of interpolation delay (`NetInput::view_tick` is the render tick).
    const LAG: u32 = 12;

    struct Puppet {
        at: Vec3,
        hurt: bool,
    }

    impl DamageTarget for Puppet {
        fn target_id(&self) -> TargetId {
            TargetId(1)
        }
        fn collider_id(&self) -> ColliderId {
            ColliderId(1)
        }
        fn position(&self) -> Vec3 {
            self.at
        }
        fn is_enemy_of_player(&self) -> bool {
            true
        }
        fn is_puppet(&self) -> bool {
            true
        }
        fn receive_damage(&mut self, _hit: DamageHit) -> bool {
            self.hurt = true;
            false
        }
    }

    fn rocket() -> ProjectileClass {
        ProjectileClass {
            push: None,
            shot_down: Default::default(),
            piercing: Default::default(),
            body: crate::free_body::Surface::DEFAULT,
            source: crate::combat_fx::ProjectileSource::NONE,
            falls_under_gravity: false,
            mass: 0.0,
            homing: false,
            add_shooter_velocity: false,
            horizontal_launch: false,
            flying_speed: ROCKET_SPEED,
            life_time: 10.0,
            ignore_launcher_period: 0.0,
            dont_explode_period: 0.0,
            explodes_on_first_touch: true,
            explodes_on_puppets: true,
            direct_damage: Pair::flat(50.0),
            area_damage: Pair::flat(0.0),
            damage_hotspot: Pair::flat(0.0),
            damage_falloff: Pair::flat(0.0),
            damage_type: DamageType::Impact,
            range_damage_owner_multiplier: 1.0,
            direct_damage_owner_multiplier: 1.0,
            stop_seeking_distance: 0.0,
            seeking_angular_velocity_deg: 0.0,
            min_power_seeking_ratio: 1.0,
            seek: SeekParams::default(),
        }
    }

    /// Where the puppet was at each host tick (index = tick).
    fn history(ticks: u32) -> Vec<Vec<DynamicCollider>> {
        (0..ticks)
            .map(|t| vec![body(1, puppet_x(t), -20.0)])
            .collect()
    }

    /// One rocket launched on the host at tick `r`, aimed at the point `aim`, with the lag the
    /// host would give it (`lag`, `0` = the live world): whether it hit the puppet.
    fn flies(past: &[Vec<DynamicCollider>], r: u32, aim: Vec3, lag: u8) -> bool {
        let mut world = ProjectileWorld::new();
        world.set_launch_lag(lag);
        world.spawn(ProjectileSpawn {
            class: rocket(),
            position: Vec3::ZERO,
            direction: aim,
            launch_velocity: None,
            shooter_velocity: Vec3::ZERO,
            fire_power: 0.0,
            owner: TargetId(99),
            damage_multiplier: 1.0,
            homing_target: None,
            max_bounces: 0,
        });
        let mut live = QueryWorld::new();
        for now in r + 1..r + 90 {
            live.set_dynamic(past[now as usize].clone());
            let puppet = Puppet {
                at: Vec3::new(puppet_x(now), 0.0, -20.0),
                hurt: false,
            };
            let mut lag = LagHistory::default();
            for t in now.saturating_sub(LAG_HISTORY as u32 - 1)..=now {
                lag.record(t.max(1), past_of(past[t as usize].clone()));
            }
            let at = |l: u8| Some(all_of(lag.at(now, now.saturating_sub(u32::from(l)))?));
            let hits = world.step_lagged(
                1.0 / TICK_HZ as f32,
                &live,
                Vec3::ZERO,
                &[&puppet as &dyn DamageTarget],
                &|_| QueryWorld::new(),
                &at,
            );
            if let Some(boom) = hits.first() {
                return boom.direct_hit.is_some();
            }
        }
        false
    }

    /// The point a client aims at: the puppet it shows at host tick `view`, led by the flight.
    fn aim_of(view: u32) -> Vec3 {
        let mut aim = Vec3::new(puppet_x(view), 0.0, -20.0);
        for _ in 0..3 {
            let flight = aim.length() / ROCKET_SPEED;
            aim = Vec3::new(puppet_x(view) + SPEED * flight, 0.0, -20.0);
        }
        aim
    }

    #[test]
    fn a_rocket_aimed_at_what_the_client_sees_hits_with_the_lag_and_misses_without() {
        let past = history(1400);
        let (mut lagged, mut live, mut behind, mut shots) = (0u32, 0u32, 0u32, 0u32);
        for i in 0..200u32 {
            let r = 150 + i * 6;
            let view = r - LAG;
            let calm = |t: u32| (-14.0..=8.0).contains(&puppet_x(t));
            if !calm(view) || !calm(r + 40) {
                continue;
            }
            shots += 1;
            let aim = aim_of(view);
            lagged += u32::from(flies(&past, r, aim, LAG as u8));
            live += u32::from(flies(&past, r, aim, 0));
            behind += u32::from(flies(&past, r, aim - Vec3::new(1.0, 0.0, 0.0), LAG as u8));
        }
        let pct = |n: u32| 100.0 * n as f32 / shots as f32;
        println!(
            "missile fairness: {shots} rockets at 5 m/s, 100 ms ping: direct hits with the lag \
             {:.1} %, in the live world {:.1} %, aimed 1 m behind (with the lag) {:.1} %",
            pct(lagged),
            pct(live),
            pct(behind)
        );
        assert!(shots >= 50, "{shots}");
        assert!(pct(lagged) >= 95.0, "{:.1} %", pct(lagged));
        assert!(pct(live) <= 10.0, "the control: {:.1} %", pct(live));
        assert!(pct(behind) <= 5.0, "{:.1} %", pct(behind));
    }

    #[test]
    fn a_hostile_lag_gains_at_most_the_rewind_limit() {
        let past = history(1400);
        let r = 400;
        // Aimed at where the puppet was 3 s ago, with the largest lag a client could ask for.
        let aim = aim_of(r - 180);
        assert!(!flies(&past, r, aim, u8::MAX));
        // The limit itself is honoured (a view that old is believed).
        let limit = MAX_REWIND_TICKS as u8;
        assert!(flies(&past, r, aim_of(r - u32::from(limit)), limit));
    }

    #[test]
    fn the_lag_costs_little_per_tick() {
        let past = history(400);
        let started = Instant::now();
        let mut steps = 0u32;
        for lag in [0u8, LAG as u8] {
            let began = Instant::now();
            for r in 100..140u32 {
                // 12 rockets in the air at once (4 seats, 3 each): launched on the same tick.
                let _ = flies(&past, r, Vec3::new(5.0, 0.0, -20.0), lag);
                steps += 1;
            }
            println!(
                "40 rockets, lag {lag}: {:?} ({:?} per rocket, history copy per tick included)",
                began.elapsed(),
                began.elapsed() / 40
            );
        }
        assert!(started.elapsed().as_secs() < 30, "{steps}");
    }
}
