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

/// T09-876: a body with a shoulder in one thing went its whole step as long as it was leaving that one: what it was
/// leaving hid everything else on its way.
#[test]
fn what_a_puppet_leaves_does_not_let_it_through_the_next_wall() {
    type Sweep = fn(&QueryWorld, &Hull, f32, Vec3, Vec3, bool) -> Slide;
    let bands: [Sweep; 2] = [slide, slide_low];
    let across = (Vec3::new(-1.0, -1.0, 3.0), Vec3::new(5.0, 4.0, 4.0));
    for (left_is_a_door, sweep) in [false, true]
        .into_iter()
        .flat_map(|d| bands.map(|b| (d, b)))
    {
        let mut level = Boxes::default();
        level.block(across.0, across.1);
        let world = if left_is_a_door {
            let mut world = level.world();
            world.set_dynamic(vec![DynamicCollider {
                position: Vec3::new(-0.2, 1.0, 0.0),
                ..door(Vec3::ZERO)
            }]);
            world
        } else {
            level.block(Vec3::new(-1.0, -1.0, -20.0), Vec3::new(0.0, 4.0, 20.0));
            level.world()
        };
        // Its shoulder is in the first; it goes along the first and a little away from it.
        let at = Vec3::new(0.1, 0.0, 0.0);
        let still = sweep(&world, &HULL, STEP, at, Vec3::new(-0.01, 0.0, 0.0), true);
        assert!(still.blocked, "it stands in the first: {still:?}");
        let out = sweep(&world, &HULL, STEP, at, Vec3::new(0.1, 0.0, 6.0), true);
        assert!(
            out.blocked && out.delta.z < 3.0,
            "{left_is_a_door}: {out:?}"
        );
        assert!(out.delta.z > 1.5, "it leaves the first: {out:?}");
    }
}

/// T09-876: a neanderthal of `1_2_approachingvillage` that a blow had thrown into a hut stood there with its head
/// through the sloping roof for as long as anybody waited: whichever way it went, the roof was in its way.
#[test]
fn a_puppet_with_its_head_through_a_sloping_roof_walks_out_from_under_it() {
    let mut level = Boxes::default();
    let p = Vec3::new;
    // 4 m high at z = -2 and down to the floor at z = 2: 1.3 m over the feet at z = 0.7.
    level.quad(
        p(-9.0, 4.0, -2.0),
        p(9.0, 4.0, -2.0),
        p(9.0, 0.0, 2.0),
        p(-9.0, 0.0, 2.0),
    );
    let world = level.world();
    let at = p(0.0, 0.0, 0.7);
    for way in [p(0.0, 0.0, -0.1), p(0.1, 0.0, 0.0), p(-0.1, 0.0, -0.05)] {
        let out = walk(&world, &HULL, at, way);
        assert!((out.delta - way).length() < 0.01, "{way}: {out:?}");
    }
    let deeper = walk(&world, &HULL, at, p(0.0, 0.0, 0.1));
    assert!(deeper.delta.length() < 0.01, "{deeper:?}");
}

#[test]
fn a_puppet_left_touching_a_wall_still_moves_away_from_it_and_along_it() {
    // The wall's face is at x = 0; each band's capsule stands exactly its own radius from it, so it
    // only touches: the sweep reports that at distance 0 whichever way the move goes.
    let mut level = Boxes::default();
    level.block(Vec3::new(-1.0, -1.0, -20.0), Vec3::new(0.0, 4.0, 20.0));
    // A second wall across the way along the first.
    level.block(Vec3::new(0.0, -1.0, 3.0), Vec3::new(5.0, 4.0, 4.0));
    let world = level.world();
    let radii = [
        HULL.probe(Vec3::ZERO, STEP, f32::MAX).2,
        HULL.probe_low(Vec3::ZERO, STEP).unwrap().2,
    ];
    type Sweep = fn(&QueryWorld, &Hull, f32, Vec3, Vec3, bool) -> Slide;
    let bands: [Sweep; 2] = [slide, slide_low];
    for (sweep, radius) in bands.into_iter().zip(radii) {
        let at = Vec3::new(radius, 0.0, 0.0);
        for (step, want) in [
            (Vec3::new(0.1, 0.0, 0.0), Vec3::new(0.1, 0.0, 0.0)),
            (Vec3::new(0.0, 0.0, 0.1), Vec3::new(0.0, 0.0, 0.1)),
            (Vec3::new(0.1, 0.0, 0.1), Vec3::new(0.1, 0.0, 0.1)),
            (Vec3::new(-0.1, 0.0, 0.1), Vec3::new(0.0, 0.0, 0.1)),
        ] {
            let out = sweep(&world, &HULL, STEP, at, step, true);
            assert!((out.delta - want).length() < 0.02, "{step:?}: {out:?}");
        }
        // Along the first wall into the second: it stops there, not beyond.
        let out = sweep(&world, &HULL, STEP, at, Vec3::new(0.0, 0.0, 6.0), true);
        assert!(out.blocked && out.delta.z > 2.0, "{out:?}");
        assert!(out.delta.z < 3.0 - radius + 0.01, "{out:?}");
    }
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

/// T03-104: only cells with somebody in them are gone through, and what comes out is what going from cell to cell gave,
/// in the same order (the slides depend on it).
#[test]
fn a_crowd_is_looked_through_cell_by_cell_without_the_empty_ones() {
    let mut crowd = Crowd::new();
    for id in 0..200u64 {
        let (a, b) = ((id * 37 % 101) as f32, (id * 53 % 89) as f32);
        crowd.add_puppet(id, body(Vec3::new(a * 0.7 - 35.0, 0.0, b * 0.7 - 31.0)));
    }
    let mut found = 0;
    for (lo, hi) in [
        ((-9, -9), (8, 8)),
        ((-40, -1), (40, 0)),
        ((5, 5), (5, 5)),
        ((60, 60), (70, 70)),
    ] {
        let mut each_cell = Vec::new();
        for x in lo.0..=hi.0 {
            for z in lo.1..=hi.1 {
                each_cell.extend(crowd.cells.get(&(x, z)).into_iter().flatten().copied());
            }
        }
        assert_eq!(crowd.puppets_in(lo, hi), each_cell);
        found += each_cell.len();
    }
    assert!(found > 20, "{found}");
    // One as wide as a country far above: its reach is more cells than could be gone through one by one.
    crowd.add_puppet(
        999,
        Body {
            radius: 1.0e6,
            ..body(Vec3::new(0.0, 5000.0, 0.0))
        },
    );
    let (from, to) = (Vec3::new(100.0, 0.0, 0.0), Vec3::new(100.1, 0.0, 0.0));
    assert_eq!(crowd.constrain(1000, &body(from), from, to), to);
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
    // The lower band is at most half its height round (0.4 m here), from 0.25 m up: the kerb's
    // top meets its round bottom, 0.15 m under that end's centre.
    let short = (0.4_f32 * 0.4 - 0.15 * 0.15).sqrt();
    assert!((low.delta.x - (5.0 - short)).abs() < 0.02, "{low:?}");
    assert!(low.contact_solid);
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

/// One body pressed into the pocket between two others on its way to a point beyond them.
fn pocket() -> (Crowd, Vec3) {
    let mut crowd = Crowd::new();
    crowd.add_puppet(1, body(Vec3::new(-0.027, 0.0, 1.583)));
    crowd.add_puppet(2, body(Vec3::new(0.798, 0.0, 1.318)));
    let me = Vec3::new(0.685, 0.0, 2.167);
    crowd.add_puppet(3, body(me));
    (crowd, me)
}

#[test]
fn a_body_pressed_into_a_pocket_settles_in_it_instead_of_shaking() {
    let (mut crowd, mut me) = pocket();
    let mut moves = Vec::new();
    for _ in 0..60 {
        let step = Vec3::new(-me.x, 0.0, -me.z).normalize() * 5.0 / 60.0;
        let next = crowd.constrain(3, &body(me), me, me + step);
        crowd.moved(3, next);
        moves.push((next - me).length());
        for other in [Vec3::new(-0.027, 0.0, 1.583), Vec3::new(0.798, 0.0, 1.318)] {
            let gap = (next.x - other.x).hypot(next.z - other.z);
            assert!(gap >= 0.85 - 2e-3, "it went into a body: {gap}");
        }
        me = next;
    }
    // Before, it bounced from one wall of the pocket to the other, 2 to 4 cm a tick for good.
    let still = moves[10..].iter().all(|&m| m < 1e-4);
    assert!(still, "it keeps moving on the spot: {moves:?}");
}

/// The step of a puppet at `at` whose mover wants `wanted`, after a touch at `touch`.
fn walk_of(at: Vec3, wanted: Vec3, dt: f32, touch: Option<Vec3>) -> crate::steer::Walk {
    crate::steer::Walk {
        at,
        wanted,
        dt,
        acceleration: 0.0,
        touch,
        turns_aside: true,
    }
}

#[test]
fn a_crowd_held_on_the_way_to_its_foe_does_not_run_on_the_spot() {
    // Nine characters run at a player in a file; the first ones stop at reach, the rest are held
    // behind and round them. A character is shown running while it moves at all
    // (`crate::facing::MIN_WANTED_SPEED`); count the ticks it is shown running while it got less
    // than 0.25 m in the last half second.
    let dt = 1.0 / 60.0;
    let speed = 5.0;
    let reach = 1.6;
    let count = 9;
    let mut at: Vec<Vec3> = (0..count)
        .map(|i| {
            let x = ((i * 37) % 7) as f32 * 0.03 - 0.1;
            Vec3::new(x, 0.0, 6.0 + 1.2 * i as f32)
        })
        .collect();
    let mut steer: Vec<crate::steer::Steering> = (0..count)
        .map(|i| crate::steer::Steering::for_key(100 + i as u64))
        .collect();
    let mut trail: Vec<Vec<Vec3>> = vec![Vec::new(); count];
    let mut on_the_spot = vec![0u32; count];
    for _ in 0..600 {
        let mut crowd = Crowd::new();
        for (i, p) in at.iter().enumerate() {
            crowd.add_puppet(i as u64 + 1, body(*p));
        }
        crowd.add_player(Vec3::ZERO);
        for i in 0..count {
            let from = at[i];
            let key = i as u64 + 1;
            let me = body(from);
            let to_foe = Vec3::new(-from.x, 0.0, -from.z);
            let wanted = if to_foe.length() > reach {
                to_foe.normalize() * speed * dt
            } else {
                Vec3::ZERO
            };
            let steered = steer[i].adjust(
                crate::steer::Switches::default(),
                &walk_of(from, wanted, dt, None),
                &mut |_| None,
            );
            let landed = crowd.constrain(key, &me, from, from + steered);
            crowd.moved(key, landed);
            let (want, got) = (wanted.length(), (landed - from).length());
            trail[i].push(landed);
            let runs = want > 0.0 && got / dt > crate::facing::MIN_WANTED_SPEED;
            let n = trail[i].len();
            if runs && n > 30 && (landed - trail[i][n - 31]).length() < 0.25 {
                on_the_spot[i] += 1;
            }
            at[i] = landed;
        }
    }
    // Before, two of them ran on the spot for over four of the ten seconds.
    let worst = on_the_spot.iter().copied().max().unwrap_or(0);
    assert!(
        worst < 60,
        "ticks shown running on the spot: {on_the_spot:?}"
    );
}

/// How many ticks each of `count` characters that run at a player along a corridor of free width
/// `width` (walls of the level on both sides, `None`: open ground) is shown running on the spot, over
/// `seconds`: the move of `Entities::think_ai` without the floor (the steering, the level's walls and the
/// crowd), `reach` the distance at which they stop to strike.
fn chase_along(count: usize, width: Option<f32>, reach: f32, seconds: f32) -> Vec<u32> {
    let dt = 1.0 / 60.0;
    let speed = 5.0;
    let world = {
        let mut level = Boxes::default();
        if let Some(width) = width {
            let half = width * 0.5;
            level.block(
                Vec3::new(half, -1.0, -3.0),
                Vec3::new(half + 1.0, 4.0, 60.0),
            );
            level.block(
                Vec3::new(-half - 1.0, -1.0, -3.0),
                Vec3::new(-half, 4.0, 60.0),
            );
        } else {
            level.block(Vec3::new(40.0, -1.0, 80.0), Vec3::new(41.0, 4.0, 81.0));
        }
        level.world()
    };
    let mut at: Vec<Vec3> = (0..count)
        .map(|i| {
            let x = ((i * 37) % 7) as f32 * 0.03 - 0.1;
            Vec3::new(x, 0.0, 6.0 + 1.2 * i as f32)
        })
        .collect();
    let mut steer: Vec<crate::steer::Steering> = (0..count)
        .map(|i| crate::steer::Steering::for_key(100 + i as u64))
        .collect();
    let mut trail: Vec<Vec<Vec3>> = vec![Vec::new(); count];
    let mut on_the_spot = vec![0u32; count];
    let mut touch: Vec<Option<Vec3>> = vec![None; count];
    let mut strikes = vec![false; count];
    for _ in 0..(seconds / dt) as usize {
        let mut crowd = Crowd::new();
        for (i, p) in at.iter().enumerate() {
            crowd.add_puppet(i as u64 + 1, body(*p));
        }
        crowd.add_player(Vec3::ZERO);
        for i in 0..count {
            let from = at[i];
            let key = i as u64 + 1;
            let me = body(from);
            let to_foe = Vec3::new(-from.x, 0.0, -from.z);
            // One that strikes does not run again at once when its neighbours push it out of reach
            // (in the game a strike lasts much longer than a tick).
            strikes[i] = to_foe.length() <= reach + if strikes[i] { 0.2 } else { 0.0 };
            let wanted = if strikes[i] {
                Vec3::ZERO
            } else {
                to_foe.normalize() * speed * dt
            };
            let steered = steer[i].adjust(
                crate::steer::Switches::default(),
                &walk_of(from, wanted, dt, touch[i]),
                &mut |probe| feel(&world, from, probe),
            );
            let kept = crowd.constrain(key, &me, from, from + steered);
            let swept = slide(&world, &HULL, STEP, from, kept - from, true);
            touch[i] = swept.contact.filter(|_| swept.blocked);
            let landed = from + swept.delta;
            crowd.moved(key, landed);
            let (want, got) = (wanted.length(), (landed - from).length());
            steer[i].note_progress(landed, want, dt);
            trail[i].push(landed);
            let runs =
                want > 0.0 && got / dt > crate::facing::MIN_WANTED_SPEED && !steer[i].stands();
            let n = trail[i].len();
            if runs && n > 30 && (landed - trail[i][n - 31]).length() < 0.25 {
                on_the_spot[i] += 1;
            }
            at[i] = landed;
        }
    }
    on_the_spot
}

/// T09-136: a puppet whose foe is behind the middle of a wall 8 m wide walks along the wall and round
/// its end.
#[test]
fn a_puppet_walks_round_a_wall_between_it_and_its_foe() {
    let dt = 1.0 / 60.0;
    let mut level = Boxes::default();
    level.block(Vec3::new(-4.0, -1.0, 4.0), Vec3::new(4.0, 4.0, 5.0));
    let world = level.world();
    for x in [-1.0_f32, 0.2, 1.5] {
        let mut steer = crate::steer::Steering::for_key(5);
        let (mut at, mut touch, mut ticks) = (Vec3::new(x, 0.0, 9.0), None, 0);
        while at.length() > 1.0 && ticks < 600 {
            let wanted = -at.normalize() * 5.0 * dt;
            let steered = steer.adjust(
                crate::steer::Switches::default(),
                &walk_of(at, wanted, dt, touch),
                &mut |probe| feel(&world, at, probe),
            );
            let swept = slide(&world, &HULL, STEP, at, steered, true);
            touch = swept.contact.filter(|_| swept.blocked);
            at += swept.delta;
            ticks += 1;
        }
        assert!(ticks < 600, "from {x}: ended at {at:?}");
        assert_eq!(steer.deblock_count(), 0, "from {x}");
    }
}

/// T09-732: characters queueing in a corridor behind those that stopped at reach are shown standing, not
/// running on the spot (before: up to 7 of 12 seconds, whatever the width of the corridor).
#[test]
fn a_crowd_queueing_in_a_corridor_does_not_run_on_the_spot() {
    for (count, width) in [(9, 3.2), (12, 2.0), (16, 2.6), (16, 4.0)] {
        let on_the_spot = chase_along(count, Some(width), 1.6, 12.0);
        let worst = on_the_spot.iter().copied().max().unwrap_or(0);
        assert!(
            worst < 30,
            "{count} in {width} m: ticks shown running on the spot: {on_the_spot:?}"
        );
    }
}

/// T09-732: a character that makes no way for a third of a second stands, shaking in place included, and
/// moves again once it gets half of what it asks.
#[test]
fn a_held_character_stands_and_a_freed_one_moves_again() {
    let dt = 1.0 / 60.0;
    let mut steer = crate::steer::Steering::for_key(1);
    let mut at = Vec3::ZERO;
    // Held: it shakes a few centimetres either way and gets nowhere.
    for tick in 0..30 {
        at.z = if tick % 2 == 0 { 0.03 } else { -0.03 };
        steer.note_progress(at, 0.08, dt);
    }
    assert!(steer.stands());
    // Creeping at a fifth of what it asks keeps it standing.
    for _ in 0..30 {
        at.z += 0.016;
        steer.note_progress(at, 0.08, dt);
    }
    assert!(steer.stands());
    // Free: it gets all of it.
    for _ in 0..40 {
        at.z += 0.08;
        steer.note_progress(at, 0.08, dt);
    }
    assert!(!steer.stands());
    // A puppet that asks for nothing is not held.
    steer.note_progress(at, 0.0, dt);
    assert!(!steer.stands());
}

/// T09-624: a spawnee that a carrying projectile brought to a ceiling has its head in the slab; it
/// is put under it (and not into the floor), and left alone where there is room.
#[test]
fn a_body_with_its_head_in_a_ceiling_is_put_under_it() {
    let mut level = Boxes::default();
    // The floor of a hall 17 m under a thin slab of a ceiling.
    level.block(Vec3::new(-50.0, -16.5, -50.0), Vec3::new(50.0, -15.5, 50.0));
    level.block(Vec3::new(-50.0, 1.385, -50.0), Vec3::new(50.0, 2.5, 50.0));
    let world = level.world();
    let top = 2.64;
    // A ball's radius under the slab: the head is 2 m in it.
    let under = Vec3::new(3.0, 0.9, 4.0);
    let put = duck_under_ceiling(&world, under, top);
    assert!(
        (put.y + top - (1.385 - 0.05)).abs() < 0.02,
        "the head is a hand under the slab: {put:?}"
    );
    assert_eq!((put.x, put.z), (3.0, 4.0));
    // Room enough: left as it is.
    let free = Vec3::new(3.0, -15.5, 4.0);
    assert_eq!(duck_under_ceiling(&world, free, top), free);
    let high = Vec3::new(3.0, -3.0, 4.0);
    assert_eq!(duck_under_ceiling(&world, high, top), high);
    // A room lower than the body: it keeps the floor.
    let mut low = Boxes::default();
    low.block(Vec3::new(-50.0, -1.0, -50.0), Vec3::new(50.0, 0.0, 50.0));
    low.block(Vec3::new(-50.0, 1.5, -50.0), Vec3::new(50.0, 2.5, 50.0));
    let low = low.world();
    let put = duck_under_ceiling(&low, Vec3::new(0.0, 0.3, 0.0), top);
    assert!(
        put.y >= -0.01 && put.y <= 0.3,
        "never under the floor: {put:?}"
    );
}

/// T09-428: the moment of inertia of a body of simple shapes, against the textbook's.
#[test]
fn the_inertia_of_shapes_is_the_textbooks() {
    let shape = |kind: i64, centre: Vec3, size: [f32; 3]| Primitive {
        kind,
        centre,
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        size,
        part: 0,
    };
    let near = |got: Option<f32>, want: f32| {
        let got = got.unwrap();
        assert!((got - want).abs() < want * 1e-3, "{got}, not {want}");
    };
    // A ball of radius 2 (its middle anywhere), a box 1 by 2 by 3, a rod 6 long.
    let ball = shape(0, Vec3::new(5.0, 1.0, 0.0), [4.0, 0.0, 0.0]);
    near(inertia_about(&[ball], Vec3::X), 0.4 * 4.0);
    let slab = shape(1, Vec3::ZERO, [1.0, 2.0, 3.0]);
    near(inertia_about(&[slab], Vec3::X), (4.0 + 9.0) / 12.0);
    near(inertia_about(&[slab], Vec3::Y * 7.0), (1.0 + 9.0) / 12.0);
    let rod = shape(3, Vec3::ZERO, [0.2, 6.0, 0.0]);
    near(inertia_about(&[rod], Vec3::X), 36.0 / 12.0 + 0.01 / 4.0);
    near(inertia_about(&[rod], Vec3::Y), 0.01 / 2.0);
    // A capsule with no straight part is a ball.
    let bead = shape(2, Vec3::ZERO, [4.0, 4.0, 0.0]);
    near(inertia_about(&[bead], Vec3::Z), 0.4 * 4.0);
    // Two balls 6 m apart along Z turn about the point between them, but not about their line.
    let two = [-3.0, 3.0].map(|z| shape(0, Vec3::new(0.0, 0.0, z), [2.0, 0.0, 0.0]));
    near(inertia_about(&two, Vec3::X), 9.0 + 0.4);
    near(inertia_about(&two, Vec3::Z), 0.4);
    assert_eq!(inertia_about(&[], Vec3::X), None);
}
