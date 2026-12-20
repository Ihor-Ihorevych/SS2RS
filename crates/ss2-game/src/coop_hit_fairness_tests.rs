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
        lag.record(tick, vec![body(1, puppet_x(tick), -20.0)]);
        for (_, shot) in up.poll(now) {
            arrived += 1;
            let past = lag.at(tick, shot.view_tick).map(<[_]>::to_vec);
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
            let view_tick = (render * u64::from(TICK_HZ) / 1_000_000) as u32;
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
    for tick in 1..=40u32 {
        lag.record(tick, vec![body(1, puppet_x(tick), -20.0)]);
    }
    let now = 40;
    let hits = |view_tick: u32, aimed_at_tick: u32| {
        let colliders = lag
            .at(now, view_tick)
            .map_or_else(|| vec![body(1, puppet_x(now), -20.0)], <[_]>::to_vec);
        cast(&colliders, Vec3::new(puppet_x(aimed_at_tick), 0.0, -20.0))
    };
    // An honest 150 ms old view is believed; so is the limit of 250 ms.
    assert!(hits(now - 9, now - 9));
    assert!(hits(now - MAX_REWIND_TICKS, now - MAX_REWIND_TICKS));
    // Nothing older is: 1 s back, tick 0, the far future, `u32::MAX` all fall back to the limit or to now.
    for view_tick in [1, 0, now, now + 1, u32::MAX, u32::MAX - 1, 1 << 31] {
        assert!(
            !hits(view_tick, now - 30),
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
        lag.record(tick, puppets);
    }
    let now = LAG_HISTORY as u32 + 1;
    let started = Instant::now();
    let mut hit = 0;
    for seat in 0..4u32 {
        for shot in 0..250u32 {
            // What `with_rewound_world` does around a seat's shot: copy the past, cast in it.
            let view_tick = now - 1 - (shot % 12);
            let colliders = lag.at(now, view_tick).map(<[_]>::to_vec).unwrap();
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
