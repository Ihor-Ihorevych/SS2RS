//! Tests of `crate::hull`: the swept capsule against walls, props, doors and other puppets
//! (T09-130).

use super::*;
use ss2_physics::query::{ColliderId, DynamicCollider, PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;

/// A level of boxes (closed, two-sided triangles) and nothing else.
#[derive(Default)]
struct Boxes {
    vertices: Vec<Vec3>,
    indices: Vec<u32>,
}

impl Boxes {
    fn quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3) {
        let base = self.vertices.len() as u32;
        self.vertices.extend([a, b, c, d]);
        self.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    fn block(&mut self, a: Vec3, b: Vec3) {
        let p = Vec3::new;
        self.quad(
            p(a.x, b.y, a.z),
            p(a.x, b.y, b.z),
            p(b.x, b.y, b.z),
            p(b.x, b.y, a.z),
        );
        self.quad(
            p(a.x, a.y, a.z),
            p(b.x, a.y, a.z),
            p(b.x, a.y, b.z),
            p(a.x, a.y, b.z),
        );
        self.quad(
            p(a.x, a.y, a.z),
            p(a.x, b.y, a.z),
            p(b.x, b.y, a.z),
            p(b.x, a.y, a.z),
        );
        self.quad(
            p(a.x, a.y, b.z),
            p(b.x, a.y, b.z),
            p(b.x, b.y, b.z),
            p(a.x, b.y, b.z),
        );
        self.quad(
            p(a.x, a.y, a.z),
            p(a.x, a.y, b.z),
            p(a.x, b.y, b.z),
            p(a.x, b.y, a.z),
        );
        self.quad(
            p(b.x, a.y, a.z),
            p(b.x, b.y, a.z),
            p(b.x, b.y, b.z),
            p(b.x, a.y, b.z),
        );
    }

    fn world(&self) -> QueryWorld {
        let mesh = TriMesh::new(&self.vertices, &self.indices).unwrap();
        let count = mesh.triangle_count();
        let mut world = QueryWorld::new();
        world
            .set_static(mesh, vec![PhysMaterialId(0); count])
            .unwrap();
        world
    }
}

const HULL: Hull = Hull {
    radius: 0.5,
    bottom: 0.0,
    top: 2.0,
    reach: 0.5,
};
const STEP: f32 = 0.5;

fn walk(world: &QueryWorld, hull: &Hull, from: Vec3, delta: Vec3) -> Slide {
    slide(world, hull, STEP, from, delta, true)
}

#[test]
fn a_puppet_walking_at_a_wall_stops_a_radius_short_of_it() {
    let mut level = Boxes::default();
    level.block(Vec3::new(5.0, -1.0, -20.0), Vec3::new(6.0, 4.0, 20.0));
    let world = level.world();
    let out = walk(&world, &HULL, Vec3::ZERO, Vec3::new(8.0, 0.0, 0.0));
    assert!(out.blocked);
    assert!(
        (out.delta.x - (5.0 - HULL.radius)).abs() < 0.02,
        "stopped at {}",
        out.delta.x
    );
    assert!(out.delta.z.abs() < 1e-4, "straight on: {:?}", out.delta);
    let normal = out.normal.unwrap();
    assert!((normal - Vec3::NEG_X).length() < 1e-3, "{normal:?}");
}

#[test]
fn a_puppet_that_walks_at_a_wall_at_an_angle_slides_along_it() {
    let mut level = Boxes::default();
    level.block(Vec3::new(5.0, -1.0, -20.0), Vec3::new(6.0, 4.0, 20.0));
    let world = level.world();
    let mut at = Vec3::ZERO;
    for _ in 0..120 {
        let step = Vec3::new(1.0, 0.0, 1.0).normalize() * 0.15;
        at += walk(&world, &HULL, at, step).delta;
    }
    assert!(at.x < 5.0 - HULL.radius + 0.01, "{at:?}");
    assert!(at.z > 10.0, "it kept going along the wall: {at:?}");
}

#[test]
fn what_is_lower_than_the_step_is_not_a_wall_and_what_is_higher_is() {
    let mut level = Boxes::default();
    level.block(Vec3::new(5.0, -1.0, -20.0), Vec3::new(6.0, 0.3, 20.0));
    let low = level.world();
    let out = walk(&low, &HULL, Vec3::ZERO, Vec3::new(8.0, 0.0, 0.0));
    assert!(!out.blocked && (out.delta.x - 8.0).abs() < 1e-4, "{out:?}");
    let mut level = Boxes::default();
    level.block(Vec3::new(5.0, -1.0, -20.0), Vec3::new(6.0, 1.8, 20.0));
    let high = level.world();
    assert!(walk(&high, &HULL, Vec3::ZERO, Vec3::new(8.0, 0.0, 0.0)).blocked);
}

#[test]
fn a_ceiling_lower_than_the_hull_does_not_hold_a_puppet_but_a_wall_under_it_does() {
    let mut level = Boxes::default();
    // A slab at 1.4 m: the hull's upper part would be inside it.
    level.block(Vec3::new(-10.0, 1.4, -10.0), Vec3::new(10.0, 1.8, 10.0));
    level.block(Vec3::new(6.0, -1.0, -10.0), Vec3::new(7.0, 4.0, 10.0));
    let world = level.world();
    let out = walk(&world, &HULL, Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0));
    assert!(!out.blocked, "walked under it: {out:?}");
    let out = walk(
        &world,
        &HULL,
        Vec3::new(3.0, 0.0, 0.0),
        Vec3::new(4.0, 0.0, 0.0),
    );
    assert!(out.blocked, "stopped at the wall under it: {out:?}");
}

#[test]
fn a_doorway_narrower_than_the_hull_stops_it_and_a_slimmer_puppet_goes_through() {
    // Two walls with a 1.0 m gap on the z axis, the puppets walk along +x through it.
    let mut level = Boxes::default();
    level.block(Vec3::new(5.0, -1.0, -20.0), Vec3::new(6.0, 4.0, -0.5));
    level.block(Vec3::new(5.0, -1.0, 0.5), Vec3::new(6.0, 4.0, 20.0));
    let world = level.world();
    let wide = Hull {
        radius: 0.7,
        bottom: 0.0,
        top: 3.0,
        reach: 0.7,
    };
    let narrow = Hull {
        radius: 0.4,
        bottom: 0.0,
        top: 1.8,
        reach: 0.4,
    };
    let ahead = Vec3::new(9.0, 0.0, 0.0);
    let out = walk(&world, &wide, Vec3::ZERO, ahead);
    assert!(out.blocked && out.delta.x < 5.0, "the wide one: {out:?}");
    let out = walk(&world, &narrow, Vec3::ZERO, ahead);
    assert!(
        !out.blocked && (out.delta.x - 9.0).abs() < 1e-3,
        "the slim one: {out:?}"
    );
}

fn door(at: Vec3) -> DynamicCollider {
    DynamicCollider {
        id: ColliderId(77),
        layers: Layers::BODY,
        shape: Shape::Box {
            half_extents: Vec3::new(0.2, 1.5, 2.0),
        },
        position: at,
        material: PhysMaterialId(0),
    }
}

#[test]
fn a_closed_door_stops_a_puppet_and_an_open_one_lets_it_through() {
    let mut world = QueryWorld::new();
    world.set_dynamic(vec![door(Vec3::new(5.0, 1.5, 0.0))]);
    let out = walk(&world, &HULL, Vec3::ZERO, Vec3::new(8.0, 0.0, 0.0));
    assert!(out.blocked && out.delta.x < 5.0, "closed: {out:?}");
    // A slide that leaves the static level out is stopped by a door all the same.
    let out = slide(
        &world,
        &HULL,
        STEP,
        Vec3::ZERO,
        Vec3::new(8.0, 0.0, 0.0),
        false,
    );
    assert!(out.blocked && out.delta.x < 5.0, "on a route: {out:?}");
    world.set_dynamic(Vec::new());
    let out = walk(&world, &HULL, Vec3::ZERO, Vec3::new(8.0, 0.0, 0.0));
    assert!(
        !out.blocked && (out.delta.x - 8.0).abs() < 1e-4,
        "open: {out:?}"
    );
}

#[test]
fn another_puppets_collider_is_not_a_wall_it_is_the_crowds_business() {
    let mut world = QueryWorld::new();
    world.set_dynamic(vec![DynamicCollider {
        id: ColliderId(5),
        layers: PUPPET_LAYER,
        shape: Shape::Sphere { radius: 0.6 },
        position: Vec3::new(3.0, 0.0, 0.0),
        material: PhysMaterialId(0),
    }]);
    let out = walk(&world, &HULL, Vec3::ZERO, Vec3::new(8.0, 0.0, 0.0));
    assert!(!out.blocked, "{out:?}");
}

#[test]
fn a_puppet_that_overlaps_a_wall_may_leave_it_but_not_go_deeper() {
    let mut level = Boxes::default();
    level.block(Vec3::new(-1.0, -1.0, -20.0), Vec3::new(1.0, 4.0, 20.0));
    let world = level.world();
    // 0.3 m from the wall's left face with a 0.5 m radius: 0.2 m inside it.
    let near = Vec3::new(-1.3, 0.0, 0.0);
    let out = walk(&world, &HULL, near, Vec3::new(-2.0, 0.0, 0.0));
    assert!(!out.blocked, "leaving: {out:?}");
    let out = walk(&world, &HULL, near, Vec3::new(0.5, 0.0, 0.0));
    assert!(out.delta.x < 0.05, "not deeper: {out:?}");
}

fn body(at: Vec3) -> Body {
    Body {
        feet: at,
        radius: 0.5,
        bottom: 0.0,
        top: 1.8,
    }
}

#[test]
fn two_puppets_do_not_end_up_inside_each_other() {
    let mut crowd = Crowd::new();
    crowd.add_puppet(1, body(Vec3::new(0.0, 0.0, 0.0)));
    crowd.add_puppet(2, body(Vec3::new(3.0, 0.0, 0.0)));
    let mut me = Vec3::new(0.0, 0.0, 0.0);
    for _ in 0..200 {
        let next = crowd.constrain(1, &body(me), me, me + Vec3::new(0.1, 0.0, 0.0));
        crowd.moved(1, next);
        me = next;
    }
    let gap = (me.x - 3.0).hypot(me.z);
    assert!(gap >= 0.85 - 1e-3, "closed in to {gap}");
    assert!(me.x > 1.9, "it walked up to it: {me:?}");
}

#[test]
fn a_puppet_slides_round_another_it_walks_at_off_centre() {
    let mut crowd = Crowd::new();
    crowd.add_puppet(1, body(Vec3::ZERO));
    crowd.add_puppet(2, body(Vec3::new(3.0, 0.0, 0.3)));
    let mut me = Vec3::ZERO;
    for _ in 0..200 {
        let next = crowd.constrain(1, &body(me), me, me + Vec3::new(0.1, 0.0, 0.0));
        crowd.moved(1, next);
        me = next;
    }
    assert!(me.x > 4.0, "it went past: {me:?}");
    assert!((me.x - 3.0).hypot(me.z - 0.3) >= 0.85 - 1e-3);
}

#[test]
fn puppets_piled_on_one_spot_move_apart_and_stay_apart() {
    let mut crowd = Crowd::new();
    for id in 1..=3 {
        crowd.add_puppet(id, body(Vec3::ZERO));
    }
    let mut at = [Vec3::ZERO; 3];
    for _ in 0..120 {
        for (i, place) in at.iter_mut().enumerate() {
            let id = i as u64 + 1;
            let next = crowd.constrain(id, &body(*place), *place, *place);
            crowd.moved(id, next);
            *place = next;
        }
    }
    for i in 0..3 {
        for j in i + 1..3 {
            let gap = (at[i] - at[j]).length();
            assert!(gap > 0.8, "{i} and {j} stand {gap} apart: {at:?}");
        }
    }
}

#[test]
fn bodies_at_other_heights_are_passed_and_the_player_is_not() {
    let mut crowd = Crowd::new();
    // Up on a roof, 5 m above: nothing to bump.
    crowd.add_puppet(2, body(Vec3::new(1.0, 5.0, 0.0)));
    crowd.add_player(Vec3::new(3.0, 0.0, 0.0));
    let from = Vec3::ZERO;
    let past_roof = crowd.constrain(1, &body(from), from, Vec3::new(1.2, 0.0, 0.0));
    assert!((past_roof.x - 1.2).abs() < 1e-5, "{past_roof:?}");
    let mut me = from;
    for _ in 0..100 {
        me = crowd.constrain(1, &body(me), me, me + Vec3::new(0.2, 0.0, 0.0));
    }
    assert!(me.x <= 3.0 - 0.85 * (0.5 + PLAYER_RADIUS) + 1e-3, "{me:?}");
}

#[test]
fn a_hull_probe_stays_inside_its_band() {
    // A kleer: 0.7 round, 3 m tall, steps 2 m: the band starts at half the height.
    let kleer = Hull {
        radius: 0.7,
        bottom: 0.0,
        top: 3.0,
        reach: 0.7,
    };
    let (centre, half, radius) = kleer.probe(Vec3::ZERO, 2.0, f32::MAX);
    assert!((centre.y - (1.55 + 3.0) * 0.5).abs() < 1e-4, "{centre:?}");
    assert!((radius - 0.7).abs() < 1e-5 && half >= 0.0);
    // A lizard 2.7 m across and 2 m tall is swept as narrow as its band is tall.
    let lizard = Hull {
        radius: 1.34,
        bottom: 0.0,
        top: 2.0,
        reach: 1.34,
    };
    let (centre, _, radius) = lizard.probe(Vec3::ZERO, 2.0, f32::MAX);
    assert!(radius <= 0.5 + 1e-4, "{radius}");
    assert!(
        centre.y - radius >= 1.0,
        "the capsule dips under its band: {centre:?}"
    );
}

#[test]
fn the_lower_band_meets_a_kerb_the_upper_one_passes_and_lets_a_ramp_and_a_low_rim_by() {
    // A 0.5 m kerb: under the upper band (it starts at half the 2 m hull), in the lower one.
    let mut level = Boxes::default();
    level.block(Vec3::new(5.0, -1.0, -20.0), Vec3::new(6.0, 0.5, 20.0));
    let world = level.world();
    assert!(!walk(&world, &HULL, Vec3::ZERO, Vec3::new(8.0, 0.0, 0.0)).blocked);
    let low = slide_low(
        &world,
        &HULL,
        2.0,
        Vec3::ZERO,
        Vec3::new(8.0, 0.0, 0.0),
        true,
    );
    assert!(low.blocked, "{low:?}");
    // The lower band is at most half its height round (0.45 m here).
    assert!((low.delta.x - (5.0 - 0.45)).abs() < 0.02, "{low:?}");
    assert!(low.contact_static);
    let contact = low.contact.unwrap();
    assert!((contact.x - 5.0).abs() < 0.02, "{contact:?}");
    // A 0.05 m rim: under the lower band, the floor's.
    let mut level = Boxes::default();
    level.block(Vec3::new(5.0, -1.0, -20.0), Vec3::new(6.0, 0.05, 20.0));
    let world = level.world();
    assert!(
        !slide_low(
            &world,
            &HULL,
            2.0,
            Vec3::ZERO,
            Vec3::new(8.0, 0.0, 0.0),
            true
        )
        .blocked
    );
    // A 30 degree ramp: walkable, not a face.
    let mut level = Boxes::default();
    let rise = 10.0 * 30.0_f32.to_radians().tan();
    level.quad(
        Vec3::new(2.0, 0.0, -20.0),
        Vec3::new(2.0, 0.0, 20.0),
        Vec3::new(12.0, rise, 20.0),
        Vec3::new(12.0, rise, -20.0),
    );
    let world = level.world();
    assert!(
        !slide_low(
            &world,
            &HULL,
            2.0,
            Vec3::ZERO,
            Vec3::new(3.0, 0.0, 0.0),
            true
        )
        .blocked
    );
}

#[test]
fn a_long_body_meets_a_wall_with_its_front() {
    let mut level = Boxes::default();
    level.block(Vec3::new(5.0, -1.0, -20.0), Vec3::new(6.0, 4.0, 20.0));
    let world = level.world();
    let long = Hull { reach: 1.5, ..HULL };
    let out = walk(&world, &long, Vec3::ZERO, Vec3::new(8.0, 0.0, 0.0));
    assert!(out.blocked);
    assert!((out.delta.x - (5.0 - 1.5)).abs() < 0.02, "{out:?}");
    // Its width passes a gap a round hull of its length would not: a 1.2 m doorway.
    let mut level = Boxes::default();
    level.block(Vec3::new(5.0, -1.0, -20.0), Vec3::new(6.0, 4.0, -0.6));
    level.block(Vec3::new(5.0, -1.0, 0.6), Vec3::new(6.0, 4.0, 20.0));
    let world = level.world();
    let out = walk(&world, &long, Vec3::ZERO, Vec3::new(8.0, 0.0, 0.0));
    assert!(!out.blocked, "{out:?}");
}

#[test]
fn a_hull_scales_with_the_puppets_stretch() {
    let big = HULL.scaled(2.0);
    assert_eq!(
        (big.radius, big.bottom, big.top, big.reach),
        (1.0, 0.0, 4.0, 1.0)
    );
    assert_eq!(HULL.scaled(0.0), HULL);
    assert_eq!(HULL.scaled(f32::NAN), HULL);
}

#[test]
fn a_flier_that_comes_down_on_a_player_does_not_sink_into_him() {
    let mut crowd = Crowd::new();
    crowd.add_player(Vec3::ZERO);
    let me = Body {
        feet: Vec3::new(0.0, 5.0, 0.0),
        radius: 0.5,
        bottom: -0.5,
        top: 0.5,
    };
    let mut at = me.feet;
    for _ in 0..100 {
        let to = at - Vec3::Y * 0.2;
        at = crowd.keep_flier_out(7, &Body { feet: at, ..me }, at, to);
        let (flat, low) = (at.x.hypot(at.z), at.y + me.bottom);
        let spacing = (me.radius + PLAYER_RADIUS) * CROWD_SPACING;
        assert!(
            flat >= spacing - 1e-3 || low >= PLAYER_HEIGHT - 1e-3,
            "inside him at {at}"
        );
    }
    // It slid off his head and came down beside him.
    assert!(at.y < PLAYER_HEIGHT, "{at}");
}

#[test]
fn a_flier_level_with_a_player_is_kept_out_of_him() {
    let mut crowd = Crowd::new();
    crowd.add_player(Vec3::ZERO);
    let me = Body {
        feet: Vec3::new(3.0, 1.0, 0.0),
        radius: 0.5,
        bottom: -0.5,
        top: 0.5,
    };
    let mut at = me.feet;
    for _ in 0..100 {
        at = crowd.keep_flier_out(7, &Body { feet: at, ..me }, at, at - Vec3::X * 0.1);
    }
    let spacing = (me.radius + PLAYER_RADIUS) * CROWD_SPACING;
    assert!(at.x.hypot(at.z) >= spacing - 1e-3, "{at}");
}

#[test]
fn a_flier_resting_on_a_player_s_head_slides_off_it() {
    let mut crowd = Crowd::new();
    crowd.add_player(Vec3::ZERO);
    let me = Body {
        feet: Vec3::new(0.2, PLAYER_HEIGHT + 0.5, 0.0),
        radius: 0.5,
        bottom: -0.5,
        top: 0.5,
    };
    let mut at = me.feet;
    for _ in 0..100 {
        at = crowd.keep_flier_out(7, &Body { feet: at, ..me }, at, at);
    }
    let spacing = (me.radius + PLAYER_RADIUS) * CROWD_SPACING;
    assert!(at.x.hypot(at.z) >= spacing - 1e-3, "{at}");
}
