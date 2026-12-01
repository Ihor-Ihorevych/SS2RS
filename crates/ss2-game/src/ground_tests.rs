//! Tests of `crate::ground`: a puppet on a ramp, on stairs, at a step it cannot climb, at a ledge,
//! in the air; and through `GameplayWorld::think_ai` (T09-125).

use super::*;
use crate::ai::AiProfile;
use crate::entities::GameplayWorld;
use crate::motion::{Environment, Model, Motion, Range};
use ss2_physics::query::{PhysMaterialId, QueryWorld};
use ss2_physics::spatial::TriMesh;
use ss2_sim::model::Transform;
use ss2_sim::record::{Record, RecordValue};

const DT: f32 = 1.0 / 60.0;

/// A level built of quads and blocks.
#[derive(Default)]
struct Level {
    vertices: Vec<Vec3>,
    indices: Vec<u32>,
}

impl Level {
    fn quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3) {
        let base = self.vertices.len() as u32;
        self.vertices.extend([a, b, c, d]);
        self.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    /// A flat floor at `y` over `x0..x1`, `z0..z1`.
    fn floor(&mut self, y: f32, x: (f32, f32), z: (f32, f32)) {
        self.quad(
            Vec3::new(x.0, y, z.0),
            Vec3::new(x.0, y, z.1),
            Vec3::new(x.1, y, z.1),
            Vec3::new(x.1, y, z.0),
        );
    }

    /// A closed box.
    fn block(&mut self, min: Vec3, max: Vec3) {
        let p = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
        let (a, b) = (min, max);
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

const LIMITS: Limits = Limits {
    step_up: 2.0,
    step_down: 8.0,
    fall: 2.5,
};

/// What a walk along +x left behind.
struct Trace {
    positions: Vec<Vec3>,
    footings: Vec<Footing>,
}

impl Trace {
    fn end(&self) -> Vec3 {
        *self.positions.last().unwrap()
    }
}

/// Walk a puppet from `start` along +x at `speed` for `seconds`.
fn walk(
    world: &QueryWorld,
    nav: Option<&NavGraph>,
    limits: &Limits,
    start: Vec3,
    speed: f32,
    seconds: f32,
) -> (Ground, Trace) {
    let env = GroundEnv {
        physics: world,
        nav,
        gravity: DEFAULT_GRAVITY,
    };
    let mut ground = Ground::default();
    let mut at = start;
    let mut trace = Trace {
        positions: vec![start],
        footings: Vec::new(),
    };
    for _ in 0..(seconds / DT).round() as usize {
        let to = at + Vec3::X * speed * DT;
        at = ground.resolve(&env, limits, at, to, DT);
        trace.positions.push(at);
        trace.footings.push(ground.footing());
    }
    (ground, trace)
}

#[test]
fn a_puppet_placed_on_the_floor_stays_at_the_floor_height() {
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    let (ground, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(0.0, 0.0, 0.0),
        8.0,
        2.0,
    );
    assert!(trace.positions.iter().all(|p| p.y.abs() < 1e-4));
    assert!((trace.end().x - 16.0).abs() < 0.01, "{:?}", trace.end());
    assert_eq!(ground.footing(), Footing::Standing(Source::Collision));
    assert_eq!(ground.refused(), 0);
}

#[test]
fn a_puppet_walks_up_a_ramp_and_over_its_top_at_the_floor_height() {
    // A 20 degree ramp from x = 0 to 10 (rising 3.64 m), a plateau beyond.
    let rise = 10.0 * 20.0_f32.to_radians().tan();
    let mut level = Level::default();
    level.floor(0.0, (-20.0, 0.0), (-20.0, 20.0));
    level.quad(
        Vec3::new(0.0, 0.0, -20.0),
        Vec3::new(0.0, 0.0, 20.0),
        Vec3::new(10.0, rise, 20.0),
        Vec3::new(10.0, rise, -20.0),
    );
    level.floor(rise, (10.0, 40.0), (-20.0, 20.0));
    let (ground, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(-5.0, 0.0, 0.0),
        8.0,
        4.0,
    );
    for p in &trace.positions {
        let want = (p.x.clamp(0.0, 10.0)) * 20.0_f32.to_radians().tan();
        assert!(
            (p.y - want).abs() < 0.02,
            "at x {} the height {} is not the floor's {want}",
            p.x,
            p.y
        );
    }
    assert!(
        trace
            .footings
            .iter()
            .all(|f| matches!(f, Footing::Standing(_))),
        "never in the air on a ramp"
    );
    assert!(
        (trace.end().y - rise).abs() < 0.02,
        "on the plateau: {:?}",
        trace.end()
    );
    assert_eq!(ground.last_fall(), None);
}

#[test]
fn a_puppet_walks_down_a_staircase_and_never_falls() {
    // Ten steps of 0.3 m, 0.5 m deep, going down along +x from a landing at 3 m.
    let mut level = Level::default();
    level.block(Vec3::new(-20.0, -1.0, -10.0), Vec3::new(0.0, 3.0, 10.0));
    for k in 0..10 {
        let top = 3.0 - 0.3 * (k + 1) as f32;
        level.block(
            Vec3::new(0.5 * k as f32, -1.0, -10.0),
            Vec3::new(0.5 * (k + 1) as f32, top, 10.0),
        );
    }
    level.block(Vec3::new(5.0, -1.0, -10.0), Vec3::new(40.0, 0.0, 10.0));
    let (ground, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(-3.0, 3.0, 0.0),
        4.0,
        5.0,
    );
    assert!(
        trace
            .footings
            .iter()
            .all(|f| matches!(f, Footing::Standing(_))),
        "a riser of 0.3 m is walked down, not fallen: {:?}",
        trace
            .footings
            .iter()
            .find(|f| !matches!(f, Footing::Standing(_)))
    );
    assert!(
        (trace.end().y - 0.0).abs() < 1e-3,
        "at the bottom: {:?}",
        trace.end()
    );
    assert_eq!(ground.last_fall(), None);
    // On the way each step's own height: the height at x is the step under it.
    for p in trace
        .positions
        .iter()
        .filter(|p| (0.0..5.0).contains(&p.x) && (p.x / 0.5).fract() > 0.01)
    {
        let k = (p.x / 0.5).floor();
        assert!((p.y - (3.0 - 0.3 * (k + 1.0))).abs() < 1e-3, "{p:?}");
    }
}

#[test]
fn a_puppet_walks_up_a_staircase_within_its_step_height() {
    let mut level = Level::default();
    level.floor(0.0, (-20.0, 0.0), (-10.0, 10.0));
    for k in 0..10 {
        level.block(
            Vec3::new(0.5 * k as f32, -1.0, -10.0),
            Vec3::new(0.5 * (k + 1) as f32, 0.3 * (k + 1) as f32, 10.0),
        );
    }
    level.block(Vec3::new(5.0, -1.0, -10.0), Vec3::new(40.0, 3.0, 10.0));
    let (_, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(-3.0, 0.0, 0.0),
        4.0,
        5.0,
    );
    assert!(
        (trace.end().y - 3.0).abs() < 1e-3,
        "on the top: {:?}",
        trace.end()
    );
    assert!(trace.end().x > 10.0, "it walked on: {:?}", trace.end());
}

#[test]
fn a_step_above_the_limit_stops_the_puppet_and_a_lower_one_does_not() {
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(5.0, -1.0, -50.0), Vec3::new(50.0, 3.0, 50.0));
    let world = level.world();
    let (ground, trace) = walk(&world, None, &LIMITS, Vec3::new(0.0, 0.0, 0.0), 8.0, 3.0);
    assert!(
        trace.end().x < 5.0 - BODY_RADIUS + 0.01,
        "stopped at the 3 m wall: {:?}",
        trace.end()
    );
    assert!(
        trace.end().x > 5.0 - BODY_RADIUS - 8.0 * DT - 0.01,
        "and not short of it: {:?}",
        trace.end()
    );
    assert!(trace.end().y.abs() < 1e-4, "{:?}", trace.end());
    assert!(ground.refused() > 0);
    // The same block, 1.5 m high: a step.
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(5.0, -1.0, -50.0), Vec3::new(50.0, 1.5, 50.0));
    let (_, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(0.0, 0.0, 0.0),
        8.0,
        3.0,
    );
    assert!(trace.end().x > 15.0, "{:?}", trace.end());
    assert!(
        (trace.end().y - 1.5).abs() < 1e-3,
        "on top of the step: {:?}",
        trace.end()
    );
    // And the 1.5 m block against a puppet that steps up 1.0 m only.
    let low = Limits {
        step_up: 1.0,
        ..LIMITS
    };
    let (_, trace) = walk(
        &level.world(),
        None,
        &low,
        Vec3::new(0.0, 0.0, 0.0),
        8.0,
        3.0,
    );
    assert!(trace.end().x < 5.0, "{:?}", trace.end());
    assert!(trace.end().y.abs() < 1e-4, "{:?}", trace.end());
}

#[test]
fn a_puppet_slides_along_a_wall_it_walks_into_at_an_angle() {
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(5.0, -1.0, -50.0), Vec3::new(6.0, 4.0, 50.0));
    let world = level.world();
    let env = GroundEnv {
        physics: &world,
        nav: None,
        gravity: DEFAULT_GRAVITY,
    };
    let mut ground = Ground::default();
    let mut at = Vec3::new(0.0, 0.0, 0.0);
    for _ in 0..120 {
        let to = at + Vec3::new(1.0, 0.0, 1.0).normalize() * 8.0 * DT;
        at = ground.resolve(&env, &LIMITS, at, to, DT);
    }
    assert!(at.x < 5.0 - BODY_RADIUS + 0.01, "{at:?}");
    assert!(at.z > 8.0, "it kept going along the wall: {at:?}");
}

#[test]
fn a_puppet_walks_off_a_ledge_within_its_fall_height_falls_lands_and_walks_on() {
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 10.0), (-50.0, 50.0));
    level.floor(-2.0, (10.0, 60.0), (-50.0, 50.0));
    let (ground, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(0.0, 0.0, 0.0),
        8.0,
        3.0,
    );
    let first_air = trace
        .footings
        .iter()
        .position(|f| matches!(f, Footing::Falling { .. }))
        .expect("it fell");
    // The fall takes sqrt(2 * 2 / 30) = 0.365 s under the level's gravity.
    let tail = trace.footings[first_air..]
        .iter()
        .take_while(|f| matches!(f, Footing::Falling { .. }))
        .count();
    let seconds = tail as f32 * DT;
    assert!((0.33..0.42).contains(&seconds), "{seconds} s in the air");
    assert!((trace.end().y + 2.0).abs() < 1e-4, "{:?}", trace.end());
    assert!(
        (ground.last_fall().unwrap() - 2.0).abs() < 1e-3,
        "{:?}",
        ground.last_fall()
    );
    assert!(
        (trace.end().x - 24.0).abs() < 0.05,
        "it kept its pace through the fall: {:?}",
        trace.end()
    );
    // Heights on the way down fall faster and faster.
    let air: Vec<f32> = trace.positions[first_air + 1..first_air + 1 + tail]
        .iter()
        .map(|p| p.y)
        .collect();
    assert!(
        air.windows(3)
            .all(|w| (w[1] - w[0]) >= (w[2] - w[1]) - 1e-4 || w[2] == -2.0),
        "{air:?}"
    );
}

#[test]
fn a_ledge_deeper_than_the_puppet_walks_off_is_an_edge_it_stops_at() {
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 10.0), (-50.0, 50.0));
    level.floor(-20.0, (10.0, 60.0), (-50.0, 50.0));
    let (ground, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(0.0, 0.0, 0.0),
        8.0,
        3.0,
    );
    assert!(trace.end().x <= 10.0, "{:?}", trace.end());
    assert!(trace.end().y.abs() < 1e-4, "{:?}", trace.end());
    assert!(
        trace
            .footings
            .iter()
            .all(|f| matches!(f, Footing::Standing(_)))
    );
    assert!(ground.refused() > 0);
    // A puppet whose record lets it fall that far (the records' 10,000) steps off.
    let bold = Limits {
        fall: 10_000.0,
        ..LIMITS
    };
    let (_, trace) = walk(
        &level.world(),
        None,
        &bold,
        Vec3::new(0.0, 0.0, 0.0),
        8.0,
        4.0,
    );
    assert!((trace.end().y + 20.0).abs() < 1e-4, "{:?}", trace.end());
}

#[test]
fn a_puppet_in_the_air_falls_from_any_height_and_lands_on_the_floor() {
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    let world = level.world();
    for height in [0.5_f32, 5.0, 60.0] {
        let (ground, trace) = walk(&world, None, &LIMITS, Vec3::new(0.0, height, 0.0), 0.0, 6.0);
        assert!(
            trace.end().y.abs() < 1e-4,
            "from {height}: {:?}",
            trace.end()
        );
        assert!((ground.last_fall().unwrap() - height).abs() < 1e-3);
        assert_eq!(trace.end().x, 0.0);
    }
    // Time to land from 5 m: sqrt(2 * 5 / 30) = 0.577 s.
    let (_, trace) = walk(&world, None, &LIMITS, Vec3::new(0.0, 5.0, 0.0), 0.0, 1.0);
    let landed = trace
        .positions
        .iter()
        .position(|p| p.y.abs() < 1e-4)
        .unwrap() as f32
        * DT;
    assert!((0.55..0.62).contains(&landed), "{landed}");
}

#[test]
fn a_puppet_below_the_floor_by_a_step_is_put_on_it_and_one_inside_a_wall_is_not_moved_through_it() {
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    let (_, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(0.0, -1.0, 0.0),
        0.0,
        0.1,
    );
    assert!(trace.end().y.abs() < 1e-4, "{:?}", trace.end());
}

#[test]
fn the_mesh_plane_is_the_floor_where_the_collision_has_none() {
    use ss2_world::nav::{NavMesh, NavNode};
    // One node, 100 x 100, a plane rising 0.1 per metre along x.
    let graph = NavGraph::new(NavMesh {
        nodes: vec![NavNode {
            x: -50,
            z: -50,
            width: 100,
            depth: 100,
            plane: [0.0, 0.1, 0.0],
            links: Vec::new(),
        }],
    });
    let (_, trace) = walk(
        &QueryWorld::new(),
        Some(&graph),
        &LIMITS,
        Vec3::new(-10.0, -1.0, 0.0),
        8.0,
        2.0,
    );
    let end = trace.end();
    assert!((end.y - 0.1 * end.x).abs() < 0.02, "{end:?}");
    assert!(end.x > 5.0);
}

#[test]
fn a_puppet_with_no_floor_known_keeps_its_height() {
    let (ground, trace) = walk(
        &QueryWorld::new(),
        None,
        &LIMITS,
        Vec3::new(0.0, 7.0, 0.0),
        8.0,
        2.0,
    );
    assert_eq!(trace.end().y, 7.0);
    assert!((trace.end().x - 16.0).abs() < 0.01);
    assert_eq!(ground.footing(), Footing::Unknown);
}

#[test]
fn a_puppet_moved_by_somebody_else_looks_for_its_floor_again() {
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.floor(10.0, (100.0, 150.0), (-50.0, 50.0));
    let world = level.world();
    let env = GroundEnv {
        physics: &world,
        nav: None,
        gravity: DEFAULT_GRAVITY,
    };
    let mut ground = Ground::default();
    let at = ground.resolve(
        &env,
        &LIMITS,
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 0.0),
        DT,
    );
    assert!(ground.is_settled_at(at));
    // A script puts it on the upper floor, 12 m up in the air: it falls to it.
    let mut at = Vec3::new(120.0, 22.0, 0.0);
    for _ in 0..180 {
        at = ground.resolve(&env, &LIMITS, at, at, DT);
    }
    assert!((at.y - 10.0).abs() < 1e-4, "{at:?}");
}

// ---- through think_ai --------------------------------------------------------------------

fn puppet_record(id: u32, at: Vec3) -> Record {
    Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

fn think(world: &mut GameplayWorld, physics: &QueryWorld, foe: Vec3, seconds: f32) {
    let profile = AiProfile::default();
    for _ in 0..(seconds / DT).round() as usize {
        world.think_ai(physics, &[foe], &profile, DT);
    }
}

fn flat_level() -> QueryWorld {
    let mut level = Level::default();
    level.floor(0.0, (-100.0, 100.0), (-100.0, 100.0));
    level.world()
}

#[test]
fn a_puppet_that_appears_in_the_air_lands_through_think_ai_and_its_model_follows() {
    let physics = flat_level();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(1, Vec3::new(3.0, 6.0, 3.0))]);
    let id = report.entities[0].1.unwrap();
    // Nobody to chase: it only falls.
    think(&mut world, &physics, Vec3::new(500.0, 0.0, 500.0), 0.3);
    let falling = world.puppet(id).unwrap();
    assert!(falling.ground.is_falling());
    assert!(
        falling.position.y < 6.0 && falling.position.y > 0.5,
        "{:?}",
        falling.position
    );
    think(&mut world, &physics, Vec3::new(500.0, 0.0, 500.0), 1.0);
    let landed = world.puppet(id).unwrap();
    assert!((landed.position - Vec3::new(3.0, 0.0, 3.0)).length() < 1e-4);
    assert!(!landed.ground.is_falling());
    assert!((landed.ground.last_fall().unwrap() - 6.0).abs() < 1e-3);
    // The model transform the app draws it with is where the puppet is.
    assert_eq!(landed.model_transform.w_axis.truncate(), landed.position);
}

#[test]
fn a_puppet_chasing_over_a_slope_keeps_to_the_floor_through_think_ai() {
    // A 15 degree slope along +x from 0 to 40 m.
    let slope = 15.0_f32.to_radians().tan();
    let mut level = Level::default();
    level.quad(
        Vec3::new(-100.0, -100.0 * slope, -100.0),
        Vec3::new(-100.0, -100.0 * slope, 100.0),
        Vec3::new(100.0, 100.0 * slope, 100.0),
        Vec3::new(100.0, 100.0 * slope, -100.0),
    );
    let physics = level.world();
    let mut world = GameplayWorld::new();
    let start = Vec3::new(-20.0, -20.0 * slope + 0.4, 0.0);
    let report = world.spawn_records(&[puppet_record(1, start)]);
    let id = report.entities[0].1.unwrap();
    let foe = Vec3::new(30.0, 30.0 * slope + 1.7, 0.0);
    for _ in 0..360 {
        world.think_ai(&physics, &[foe], &AiProfile::default(), DT);
        let p = world.puppet(id).unwrap().position;
        if !world.puppet(id).unwrap().ground.is_falling() {
            assert!((p.y - p.x * slope).abs() < 0.02, "{p:?}");
        }
    }
    let end = world.puppet(id).unwrap().position;
    assert!(end.x > 20.0, "it climbed the slope: {end:?}");
    assert!((end.y - end.x * slope).abs() < 0.02, "{end:?}");
}

fn aircraft_motion() -> Motion {
    let flight = Environment {
        acceleration: 1.0,
        deceleration: 1.0,
        speed: Range {
            min: 10.0,
            max: 10.0,
        },
        moving_rotation: Range {
            min: 90.0,
            max: 90.0,
        },
        standing_rotation: Range {
            min: 90.0,
            max: 90.0,
        },
    };
    Motion {
        model: Model::Aircraft,
        environments: [None, Some(flight), None],
        abilities: 0,
        allowed_angle: 180.0,
        same_velocity_all_difficulties: false,
        look_cone: 0.0,
        step_up: 2.0,
        step_down: 8.0,
        fall_height: 10_000.0,
    }
}

#[test]
fn a_flier_a_fixed_mount_and_a_puppet_on_the_air_medium_are_not_pulled_down() {
    let physics = flat_level();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        puppet_record(1, Vec3::new(0.0, 8.0, 0.0)),
        puppet_record(2, Vec3::new(10.0, 8.0, 0.0)),
        puppet_record(3, Vec3::new(20.0, 8.0, 0.0)),
    ]);
    let ids: Vec<_> = report.entities.iter().map(|e| e.1.unwrap()).collect();
    world.puppet_mut(ids[0]).unwrap().motion = Some(aircraft_motion());
    world.puppet_mut(ids[1]).unwrap().fixed_mount = true;
    // A legged puppet that has the fly ability: air medium (`MA_FLY`).
    let mut flier = aircraft_motion();
    flier.model = Model::Legged;
    flier.abilities = crate::motion::MA_FLY;
    flier.environments = [
        Some(flier.environments[1].unwrap()),
        flier.environments[1],
        None,
    ];
    world.puppet_mut(ids[2]).unwrap().motion = Some(flier);
    think(&mut world, &physics, Vec3::new(500.0, 0.0, 500.0), 2.0);
    for id in ids {
        assert_eq!(world.puppet(id).unwrap().position.y, 8.0, "{id:?}");
    }
}

#[test]
fn a_knocked_out_or_passive_puppet_in_the_air_still_falls() {
    let physics = flat_level();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(1, Vec3::new(0.0, 4.0, 0.0))]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().passive = true;
    think(&mut world, &physics, Vec3::new(500.0, 0.0, 500.0), 2.0);
    assert!(world.puppet(id).unwrap().position.y.abs() < 1e-4);
}

#[test]
fn a_standing_puppet_costs_no_floor_query() {
    use ss2_physics::geometry::Ray;
    use ss2_physics::query::{Hit, Overlap, QueryError, QueryFilter, Shape};
    use std::cell::Cell;
    struct Counting<'a> {
        inner: &'a QueryWorld,
        rays: Cell<u32>,
    }
    impl SpatialQuery for Counting<'_> {
        fn raycast(&self, ray: &Ray, max: f32, filter: &QueryFilter) -> Option<Hit> {
            self.rays.set(self.rays.get() + 1);
            self.inner.raycast(ray, max, filter)
        }
        fn raycast_all(&self, ray: &Ray, max: f32, filter: &QueryFilter, out: &mut Vec<Hit>) {
            self.inner.raycast_all(ray, max, filter, out);
        }
        fn shapecast(
            &self,
            s: &Shape,
            from: Vec3,
            d: Vec3,
            f: &QueryFilter,
        ) -> Result<Option<Hit>, QueryError> {
            self.inner.shapecast(s, from, d, f)
        }
        fn overlap(
            &self,
            s: &Shape,
            at: Vec3,
            f: &QueryFilter,
            out: &mut Vec<Overlap>,
        ) -> Result<(), QueryError> {
            self.inner.overlap(s, at, f, out)
        }
    }
    let world = flat_level();
    let counting = Counting {
        inner: &world,
        rays: Cell::new(0),
    };
    let env = GroundEnv {
        physics: &counting,
        nav: None,
        gravity: DEFAULT_GRAVITY,
    };
    let mut ground = Ground::default();
    let mut at = Vec3::ZERO;
    at = ground.resolve(&env, &LIMITS, at, at, DT);
    let after_settling = counting.rays.get();
    for _ in 0..100 {
        at = ground.resolve(&env, &LIMITS, at, at, DT);
    }
    assert_eq!(
        counting.rays.get(),
        after_settling,
        "a puppet that stays does not ask again"
    );
    // Walking asks twice a tick: the wall probe and the floor.
    let before = counting.rays.get();
    for _ in 0..10 {
        let to = at + Vec3::X * 0.1;
        at = ground.resolve(&env, &LIMITS, at, to, DT);
    }
    assert_eq!(counting.rays.get() - before, 20);
}

/// T09-125: the heights a puppet walks by on the ground are the step limits of the navigation
/// mover and the allowed fall, the instance override first.
#[test]
fn the_ground_limits_are_the_steps_and_the_allowed_fall_with_the_instance_override_first() {
    let settings = crate::navigation::NavSettings::default();
    let none = settings.ground_limits(None);
    assert_eq!(
        (none.step_up, none.step_down, none.fall),
        (
            crate::navigation::DEFAULT_STEP_UP,
            crate::navigation::DEFAULT_STEP_DOWN,
            DEFAULT_FALL_HEIGHT
        )
    );
    let record = Motion {
        step_up: 4.0,
        step_down: 3.0,
        fall_height: 10_000.0,
        ..aircraft_motion()
    };
    let limits = settings.ground_limits(Some(&record));
    assert_eq!(
        (limits.step_up, limits.step_down, limits.fall),
        (4.0, 3.0, 10_000.0)
    );
    let placed = crate::navigation::NavSettings {
        instance_step_up: 1.0,
        custom_fall_height: 1.5,
        ..settings
    };
    let limits = placed.ground_limits(Some(&record));
    assert_eq!(
        (limits.step_up, limits.step_down, limits.fall),
        (1.0, 3.0, 1.5)
    );
    // The deepest ledge it walks off is the larger of the step down and the fall.
    assert_eq!(limits.walk_off(), 3.0);
}
