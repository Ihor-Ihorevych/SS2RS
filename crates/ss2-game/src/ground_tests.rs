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
        self.world_of(PhysMaterialId(0))
    }

    fn world_of(&self, material: PhysMaterialId) -> QueryWorld {
        let mesh = TriMesh::new(&self.vertices, &self.indices).unwrap();
        let count = mesh.triangle_count();
        let mut world = QueryWorld::new();
        world.set_static(mesh, vec![material; count]).unwrap();
        world
    }
}

const LIMITS: Limits = Limits {
    step_up: 2.0,
    step_down: 8.0,
    fall: 2.5,
    jump: 10.0,
    jump_slope_cos: 0.5,
    brake: DEFAULT_BRAKE,
    drive: DEFAULT_DRIVE,
    huge: false,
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
        platforms: false,
        doors: &[],
        owned: &[],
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
fn a_puppet_walks_up_a_stair_and_climbs_what_is_higher_by_its_auto_jumps() {
    // Risers of 0.5 m are faces the hull meets (above what its round bottom rides over): the
    // puppet hops up them by the auto-jump, at most one jump a second (T09-134).
    let mut level = Level::default();
    level.floor(0.0, (-20.0, 0.0), (-10.0, 10.0));
    for k in 0..6 {
        level.block(
            Vec3::new(1.5 * k as f32, -1.0, -10.0),
            Vec3::new(1.5 * (k + 1) as f32, 0.5 * (k + 1) as f32, 10.0),
        );
    }
    level.block(Vec3::new(9.0, -1.0, -10.0), Vec3::new(40.0, 3.0, 10.0));
    let (ground, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(-3.0, 0.0, 0.0),
        4.0,
        12.0,
    );
    assert!(
        (trace.end().y - 3.0).abs() < 1e-3,
        "on the top: {:?}",
        trace.end()
    );
    assert!(trace.end().x > 10.0, "it walked on: {:?}", trace.end());
    assert!(ground.jumps() >= 2, "{} jumps", ground.jumps());
    // A stair of 0.3 m risers is walked without a jump or a stop.
    let mut level = Level::default();
    level.floor(0.0, (-20.0, 0.0), (-10.0, 10.0));
    for k in 0..10 {
        level.block(
            Vec3::new(0.5 * k as f32, -1.0, -10.0),
            Vec3::new(0.5 * (k + 1) as f32, 0.3 * (k + 1) as f32, 10.0),
        );
    }
    level.block(Vec3::new(5.0, -1.0, -10.0), Vec3::new(40.0, 3.0, 10.0));
    let (ground, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(-3.0, 0.0, 0.0),
        4.0,
        3.0,
    );
    assert!((trace.end().y - 3.0).abs() < 1e-3, "{:?}", trace.end());
    assert!(trace.end().x > 8.5, "never stopped: {:?}", trace.end());
    assert_eq!(ground.jumps(), 0);
    assert!(
        trace
            .footings
            .iter()
            .all(|f| matches!(f, Footing::Standing(_)))
    );
}

#[test]
fn a_wall_above_the_jump_stops_the_puppet_and_a_lower_step_is_jumped_onto() {
    let radius = Hull::STAND_IN.radius;
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(5.0, -1.0, -50.0), Vec3::new(50.0, 3.0, 50.0));
    let world = level.world();
    let (ground, trace) = walk(&world, None, &LIMITS, Vec3::new(0.0, 0.0, 0.0), 8.0, 3.0);
    assert!(
        trace.end().x < 5.0 - radius + 0.01,
        "stopped at the 3 m wall: {:?}",
        trace.end()
    );
    assert!(
        trace.end().x > 5.0 - radius - 8.0 * DT - 0.02,
        "and not short of it: {:?}",
        trace.end()
    );
    assert!(trace.end().y.abs() < 1e-4, "{:?}", trace.end());
    assert!(ground.refused() > 0);
    // The same block, 1 m high: a step.
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(5.0, -1.0, -50.0), Vec3::new(50.0, 1.0, 50.0));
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
        (trace.end().y - 1.0).abs() < 1e-3,
        "on top of the step: {:?}",
        trace.end()
    );
    // 1.5 m: higher than half the 2.1 m hull, but under the 1.67 m a 10 m/s jump reaches in a
    // gravity of 30: the auto-jump takes the puppet onto it (T09-134).
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(5.0, -1.0, -50.0), Vec3::new(50.0, 1.5, 50.0));
    let (ground, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(0.0, 0.0, 0.0),
        8.0,
        3.0,
    );
    assert!(trace.end().x > 10.0, "{:?}", trace.end());
    assert!((trace.end().y - 1.5).abs() < 1e-3, "{:?}", trace.end());
    assert_eq!(ground.jumps(), 1);
    // 1.8 m: above the jump.
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(5.0, -1.0, -50.0), Vec3::new(50.0, 1.8, 50.0));
    let (ground, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(0.0, 0.0, 0.0),
        8.0,
        3.0,
    );
    assert!(trace.end().x < 5.0, "{:?}", trace.end());
    assert_eq!(ground.jumps(), 0);
    // And a 1.0 m block against a puppet whose jump (4 m/s) reaches 0.27 m only.
    let low = Limits {
        jump: 4.0,
        ..LIMITS
    };
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(5.0, -1.0, -50.0), Vec3::new(50.0, 1.0, 50.0));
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
fn a_fence_thinner_than_the_jump_looks_ahead_holds_the_puppet_and_a_deep_rock_does_not() {
    // A 1 m fence 0.1 m thick: the auto-jump's ray down lands beyond it, on the ground the
    // puppet stands on, so there is no top to jump onto (T09-134, the original's rule).
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(5.0, -1.0, -50.0), Vec3::new(5.1, 1.0, 50.0));
    let (ground, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(0.0, 0.0, 0.0),
        8.0,
        3.0,
    );
    assert!(trace.end().x < 5.0, "held at the fence: {:?}", trace.end());
    assert_eq!(ground.jumps(), 0);
    assert_eq!(ground.last_refusal(), Some(Refusal::Wall));
    // A 0.6 m kerb, also only 0.1 m deep, with the ground beyond 1 m lower: the ray down finds
    // nothing and a full jump takes the puppet over.
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 5.0), (-50.0, 50.0));
    level.floor(-1.0, (5.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(5.0, -1.0, -50.0), Vec3::new(5.1, 0.6, 50.0));
    let (ground, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(0.0, 0.0, 0.0),
        8.0,
        3.0,
    );
    assert!(trace.end().x > 10.0, "over the kerb: {:?}", trace.end());
    assert!((trace.end().y + 1.0).abs() < 1e-3, "{:?}", trace.end());
    assert_eq!(ground.jumps(), 1);
    // A 0.8 m rock 2 m deep: climbed.
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(5.0, -1.0, -50.0), Vec3::new(7.0, 0.8, 50.0));
    let (ground, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(0.0, 0.0, 0.0),
        8.0,
        3.0,
    );
    assert!(trace.end().x > 10.0, "{:?}", trace.end());
    assert!(ground.jumps() >= 1);
}

#[test]
fn a_ceiling_over_the_puppet_stops_the_jump() {
    // A 1 m step with a ceiling 1.6 m over the ground before it (the hull goes under it, its
    // upper part is left out): the ray up is blocked.
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(5.0, -1.0, -50.0), Vec3::new(50.0, 1.0, 50.0));
    level.block(Vec3::new(-50.0, 1.6, -50.0), Vec3::new(5.0, 4.0, 50.0));
    let (ground, trace) = walk(
        &level.world(),
        None,
        &LIMITS,
        Vec3::new(0.0, 0.0, 0.0),
        8.0,
        3.0,
    );
    assert!(trace.end().x < 5.0, "{:?}", trace.end());
    assert_eq!(ground.jumps(), 0);
    // A gravity of 30 and a jump of 10 m/s reach 1.67 m.
    assert!((LIMITS.climb(DEFAULT_GRAVITY) - 10.0 * 10.0 / 60.0).abs() < 1e-5);
}

/// T09-622: what lies over the puppet's head (a walkway, a lintel, a roof slab) is not a floor it
/// walks up to, however high its step-up is.
#[test]
fn a_puppet_walking_under_a_walkway_or_a_slab_is_not_put_on_top_of_it() {
    let tall = Limits {
        step_up: 9.0,
        ..LIMITS
    };
    for slab in [false, true] {
        let mut level = Level::default();
        level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
        // A sheet 4 m up from x 0 on, or a slab 0.5 m thick.
        if slab {
            level.block(Vec3::new(0.0, 4.0, -50.0), Vec3::new(30.0, 4.5, 50.0));
        } else {
            level.floor(4.0, (0.0, 30.0), (-50.0, 50.0));
        }
        let (_, trace) = walk(
            &level.world(),
            None,
            &tall,
            Vec3::new(-2.0, 0.0, 0.0),
            4.0,
            3.0,
        );
        assert!(trace.end().x > 5.0, "{:?}", trace.end());
        assert!(
            trace.positions.iter().all(|p| p.y.abs() < 1e-3),
            "climbed onto the roof (slab {slab}): {:?}",
            trace.positions.iter().map(|p| p.y).fold(0.0f32, f32::max)
        );
    }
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
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let mut ground = Ground::default();
    let mut at = Vec3::new(0.0, 0.0, 0.0);
    for _ in 0..120 {
        let to = at + Vec3::new(1.0, 0.0, 1.0).normalize() * 8.0 * DT;
        at = ground.resolve(&env, &LIMITS, at, to, DT);
    }
    assert!(at.x < 5.0 - Hull::STAND_IN.radius + 0.01, "{at:?}");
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

/// T09-870: the dogs of `1_5_city_suburbs` stand on a balcony 9 m up, where the mesh has no node.
/// They stopped at its edge for good; the original's walk knows no edge.
#[test]
fn a_puppet_whose_way_leads_over_a_deep_ledge_falls_and_walks_on() {
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 10.0), (-50.0, 50.0));
    level.floor(-20.0, (10.0, 60.0), (-50.0, 50.0));
    let (ground, trace) = walk(&level.world(), None, &LIMITS, Vec3::ZERO, 8.0, 4.0);
    assert!((trace.end().y + 20.0).abs() < 1e-4, "{:?}", trace.end());
    assert!(trace.end().x > 25.0, "{:?}", trace.end());
    assert_eq!(ground.refused(), 0);
    let fell = ground.last_fall().expect("it fell");
    assert!((fell - 20.0).abs() < 1e-3, "{fell}");
}

/// T09-876: a clown of `3_3_chaolin_chambers` that a blast had thrown onto the roof of the hall, outside the level,
/// ran along its rim for ever, and the script waited for its death. The original's falls out of the level.
#[test]
fn a_puppet_falls_out_of_the_level_where_that_has_no_floor_at_all() {
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 10.0), (-50.0, 50.0));
    let (ground, trace) = walk(&level.world(), None, &LIMITS, Vec3::ZERO, 8.0, 5.0);
    assert!(trace.end().x > 10.0, "{:?}", trace.end());
    assert!(trace.end().y < -100.0, "{:?}", trace.end());
    assert!(
        matches!(ground.footing(), Footing::Falling { .. }),
        "{ground:?}"
    );
    assert_eq!(ground.refused(), 0);
    // A boss as big as a house does not drop through where the ray under its middle finds nothing.
    let huge = Limits {
        huge: true,
        ..LIMITS
    };
    let (ground, trace) = walk(&level.world(), None, &huge, Vec3::ZERO, 8.0, 5.0);
    assert!(trace.end().x <= 10.0, "{:?}", trace.end());
    assert!(trace.end().y.abs() < 1e-4, "{:?}", trace.end());
    assert_eq!(ground.last_refusal(), Some(Refusal::Hole));
}

/// The giants of `1_8_bossarena` wade in under the open edge of the arena's floor, where the ground outside ends:
/// they come up through that floor and are not lost under it.
#[test]
fn a_puppet_that_waded_under_a_floor_comes_up_on_it_where_the_ground_below_ends() {
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 3.0), (-50.0, 50.0));
    level.floor(1.4, (1.0, 50.0), (-50.0, 50.0));
    let world = level.world();
    let env = GroundEnv {
        physics: &world,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let mut ground = Ground::default();
    let mut at = Vec3::new(-2.0, 0.0, 0.0);
    for _ in 0..(2.0 / DT) as usize {
        // No walls: a wide body's lower band lets it in under the edge.
        at = ground.resolve_with(&env, &LIMITS, None, at, at + Vec3::X * 4.0 * DT, DT);
        assert!(at.x > 2.9 || at.y.abs() < 1e-4, "{at:?}");
    }
    assert!(at.x > 5.0 && (at.y - 1.4).abs() < 1e-4, "{at:?}");
}

/// A crack between two pieces of the floor holds up nobody and drops nobody.
#[test]
fn a_puppet_walks_over_a_crack_in_the_floor() {
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 10.0), (-50.0, 50.0));
    level.floor(0.0, (10.3, 60.0), (-50.0, 50.0));
    let world = level.world();
    for speed in [1.0, 8.0] {
        let start = Vec3::new(9.0, 0.0, 0.0);
        let (ground, trace) = walk(&world, None, &LIMITS, start, speed, 2.0);
        assert!(
            trace.end().distance(start + Vec3::X * 2.0 * speed) < 0.01,
            "{:?}",
            trace.end()
        );
        assert!(trace.positions.iter().all(|p| p.y.abs() < 1e-4));
        assert_eq!(ground.refused(), 0);
    }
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
fn a_puppet_that_leaps_up_a_slope_lands_on_it_and_does_not_sink_through_it() {
    // T09-180: a single sheet of a 40 degree ramp over nothing at all (the retail `1_5` corridor
    // is built so): a puppet that leaps along it rises less than the ramp does, ends its step
    // under the surface and, with the window of a fall only 5 cm over its feet, fell through the
    // sheet and on for good.
    let tan = 40.0_f32.to_radians().tan();
    let mut level = Level::default();
    level.quad(
        Vec3::new(0.0, 0.0, -20.0),
        Vec3::new(0.0, 0.0, 20.0),
        Vec3::new(30.0, 30.0 * tan, 20.0),
        Vec3::new(30.0, 30.0 * tan, -20.0),
    );
    let world = level.world();
    let env = GroundEnv {
        physics: &world,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    for speed in [2.0_f32, 4.0, 8.0] {
        let mut ground = Ground::default();
        let mut at = Vec3::new(2.0, 2.0 * tan + 0.02, 0.0);
        ground.leap(at, 2.0);
        // To the end of the sheet at the most: there it falls off it (T09-876).
        for _ in 0..(3.4 / DT) as usize {
            let to = at + Vec3::X * speed * DT;
            at = ground.resolve(&env, &LIMITS, at, to, DT);
            let sheet = at.x.clamp(0.0, 30.0) * tan;
            assert!(
                at.y > sheet - 0.02,
                "speed {speed}: under the ramp at {at:?}, its surface is {sheet}"
            );
        }
        assert!(matches!(ground.footing(), Footing::Standing(_)), "{speed}");
    }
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

/// T09-870: the clowns of `3_2_chifang_city` appear inside closed tents, whose faces look outwards.
/// The original's body meets a model's face from its front only: they walk out through the wall,
/// and what is outside does not get in. They stood at the canvas for good.
#[test]
fn a_puppet_made_inside_a_closed_hut_walks_out_and_not_back_in() {
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(-3.0, -0.5, -3.0), Vec3::new(3.0, 4.0, 3.0));
    let hull = Hull {
        radius: 0.5,
        bottom: 0.0,
        top: 2.0,
        reach: 0.5,
    };
    for one_sided in [true, false] {
        let mut mesh = TriMesh::new(&level.vertices, &level.indices).unwrap();
        let count = mesh.triangle_count();
        mesh.set_one_sided(vec![one_sided; count]);
        let mut world = QueryWorld::new();
        world
            .set_static(mesh, vec![PhysMaterialId(0); count])
            .unwrap();
        let env = GroundEnv {
            physics: &world,
            nav: None,
            gravity: DEFAULT_GRAVITY,
            platforms: false,
            doors: &[],
            owned: &[],
        };
        let mut ground = Ground::default();
        let mut go = |mut at: Vec3, speed: f32| {
            for _ in 0..120 {
                let to = at + Vec3::X * speed * DT;
                at = ground.resolve_with(&env, &LIMITS, Some(Walls::of(&hull)), at, to, DT);
            }
            at
        };
        let out = go(Vec3::ZERO, 5.0);
        assert!(out.y.abs() < 1e-3, "{out}");
        if one_sided {
            assert!((out.x - 10.0).abs() < 0.1, "{out}");
            let back = go(out, -5.0);
            assert!((back.x - 3.5).abs() < 0.05, "{back}");
        } else {
            assert!((out.x - 2.5).abs() < 0.05, "{out}");
        }
    }
}

#[test]
fn a_puppet_that_starts_inside_a_wall_is_pushed_out_of_it_and_walks_on() {
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(5.0, -1.0, -50.0), Vec3::new(6.0, 4.0, 50.0));
    let world = level.world();
    let env = GroundEnv {
        physics: &world,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let hull = Hull::STAND_IN;
    let clear = |at: Vec3| {
        hull::overlaps(
            &world,
            &hull,
            LIMITS.climb(DEFAULT_GRAVITY),
            hull::MIN_BAND,
            at,
            INSIDE_SHRINK,
        ) == Some(false)
    };
    // Its hull (the narrow band the check uses is 15 cm round) in the face by 3, 8 and 13 cm.
    for start in [
        Vec3::new(4.9, 0.0, 0.0),
        Vec3::new(4.95, 0.0, 3.0),
        Vec3::new(5.0, 0.0, -2.0),
    ] {
        assert!(!clear(start), "{start:?} is a place inside the wall");
        let mut ground = Ground::default();
        let mut at = start;
        // Standing still: the puppet is moved out at once.
        at = ground.resolve(&env, &LIMITS, at, at, DT);
        assert!(clear(at), "{start:?} -> {at:?}");
        assert!(at.distance(start) < 1.5, "{start:?} -> {at:?}");
        assert!(at.y.abs() < 0.01, "on the floor: {at:?}");
        // And it goes on walking along the wall without going back in.
        for _ in 0..60 {
            let to = at + Vec3::new(1.0, 0.0, 1.0).normalize() * 6.0 * DT;
            at = ground.resolve(&env, &LIMITS, at, to, DT);
            assert!(clear(at), "{start:?} -> {at:?}");
        }
    }
}

#[test]
fn a_puppet_walking_at_a_low_block_never_has_its_hull_in_it() {
    // A guard for the check at the end of a step (T09-149): whatever the floor does under the
    // move (the block is climbed by a hop or held), no tick ends with the hull in the block.
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(3.0, 0.0, -50.0), Vec3::new(9.0, 0.6, 50.0));
    let world = level.world();
    let env = GroundEnv {
        physics: &world,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let hull = Hull::STAND_IN;
    let mut ground = Ground::default();
    let mut at = Vec3::new(0.0, 0.0, 0.0);
    for _ in 0..240 {
        let to = at + Vec3::X * 5.0 * DT;
        at = ground.resolve(&env, &LIMITS, at, to, DT);
        let inside = hull::overlaps(
            &world,
            &hull,
            LIMITS.climb(DEFAULT_GRAVITY),
            hull::MIN_BAND,
            at,
            INSIDE_SHRINK,
        );
        assert_eq!(inside, Some(false), "{at:?}");
    }
}

/// The middles of three stumps 0.1 m wide round the origin, each `near` it.
fn stumps(near: f32) -> impl Iterator<Item = Vec3> {
    (0..3).map(move |turn| {
        let angle = turn as f32 * std::f32::consts::TAU / 3.0;
        Vec3::new(angle.cos(), 0.0, angle.sin()) * (near + 0.05)
    })
}

/// Push a body 0.9 m wide that stands at `start` in `world` along `way` for a second; where it is at each tick.
fn push_on(world: &QueryWorld, start: Vec3, way: Vec3) -> Vec<Vec3> {
    let env = GroundEnv {
        physics: world,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let walls = Walls {
        hull: &Hull::STAND_IN,
        statics: true,
    };
    let mut ground = Ground::default();
    let mut at = start;
    (0..60)
        .map(|_| {
            at = ground.resolve_with(&env, &LIMITS, Some(walls), at, at + way * 4.0 * DT, DT);
            at
        })
        .collect()
}

/// T09-878: Kleers of `7_3_arenas_desertstadium` that had jumped in among the columns and the stumps of its ruins
/// stood there for good: the body was in stone on every side, and whichever way it went, it went into one.
#[test]
fn a_puppet_that_came_down_between_things_closer_than_it_is_wide_walks_out() {
    // Stumps in the lower part of the body, and columns that only its skin is in.
    for (near, high) in [(0.3, 0.8), (0.44, 5.0)] {
        let mut level = Level::default();
        level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
        for at in stumps(near) {
            let half = Vec3::new(0.05, 0.0, 0.05);
            level.block(at - half, at + half + Vec3::Y * high);
        }
        let world = level.world();
        for turn in 0..6 {
            let angle = turn as f32 * std::f32::consts::TAU / 6.0;
            let way = Vec3::new(angle.cos(), 0.0, angle.sin());
            let trace = push_on(&world, Vec3::ZERO, way);
            // Its middle goes through nothing that is over its knees, however it pushes, and between two it goes out.
            for at in &trace {
                let through =
                    stumps(near).any(|s| (at.x - s.x).abs() < 0.049 && (at.z - s.z).abs() < 0.049);
                assert!(!through || at.y + 0.6 >= high, "{near} {turn}: {at:?}");
            }
            let end = trace[59];
            assert!(
                turn % 2 == 0 || end.dot(way) > 3.0,
                "{near} {turn}: {end:?}"
            );
        }
    }
}

#[test]
fn a_puppet_shut_in_by_walls_without_a_gap_does_not_get_out_through_them() {
    // Four walls, 5 m high, that only its skin is in.
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    let p = Vec3::new;
    level.block(p(0.44, 0.0, -2.0), p(0.5, 5.0, 2.0));
    level.block(p(-0.5, 0.0, -2.0), p(-0.44, 5.0, 2.0));
    level.block(p(-2.0, 0.0, 0.44), p(2.0, 5.0, 0.5));
    level.block(p(-2.0, 0.0, -0.5), p(2.0, 5.0, -0.44));
    let world = level.world();
    for turn in 0..12 {
        let angle = turn as f32 * std::f32::consts::TAU / 12.0;
        let trace = push_on(&world, Vec3::ZERO, p(angle.cos(), 0.0, angle.sin()));
        let held = |at: &Vec3| at.x.abs() < 0.44 && at.z.abs() < 0.44;
        assert!(trace.iter().all(held), "{turn}: {:?}", trace[59]);
    }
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
        platforms: false,
        doors: &[],
        owned: &[],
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

/// `record` with senses through walls: the foe is a point the puppet is told about, not an enemy
/// it must see past the wall that is in the way.
fn sensing(record: Record) -> Record {
    record.member("SPuppetEntity", "1300", RecordValue::Int(8))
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
        slow_limit: 2.5,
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
        jump_speed: crate::motion::DEFAULT_JUMP_SPEED,
        jump_slope: crate::motion::DEFAULT_JUMP_SLOPE,
        patrol_thrust: None,
        pass_speed: 0.0,
        steer_radius: 0.0,
        steer_limit: None,
        turn_ease: 0.0,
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

/// T09-099: a walker takes a moment to its full speed, skids when it stops pushing, and does not skid over an edge.
#[test]
fn a_puppet_builds_up_speed_and_skids_to_a_stop_through_think_ai() {
    let physics = flat_level();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(1, Vec3::ZERO)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().motion = Some(crate::motion::tests::walker());
    let foe = Vec3::new(90.0, 1.7, 0.0);
    let mut speeds = Vec::new();
    let tick = |world: &mut GameplayWorld| {
        let from = world.puppet(id).unwrap().position;
        world.think_ai(&physics, &[foe], &AiProfile::default(), DT);
        (world.puppet(id).unwrap().position - from).length() / DT
    };
    for _ in 0..180 {
        speeds.push(tick(&mut world));
    }
    let top = *speeds.last().unwrap();
    assert!(top > 1.0, "{top}");
    let start = speeds.iter().position(|s| *s > 0.0).unwrap();
    assert!(
        (speeds[start] - 40.0 * DT).abs() < 0.05,
        "{}",
        speeds[start]
    );
    assert!(speeds.windows(2).all(|w| w[1] >= w[0] - 1e-3), "{speeds:?}");
    world.puppet_mut(id).unwrap().script.ai_disabled = true;
    let way: f32 = (0..60).map(|_| tick(&mut world) * DT).sum();
    let expected = top * top / 80.0;
    assert!(
        way > 0.5 * expected && way < expected,
        "{way} of {expected}"
    );
    assert_eq!(tick(&mut world), 0.0);
}

/// T09-800: a walker's forces go by what it walks on: on ice it gets up to speed far more slowly, and the floor is
/// remembered only while it stands.
#[test]
fn a_walker_on_ice_gets_up_to_speed_by_the_ice_s_friction() {
    let mut level = Level::default();
    level.floor(0.0, (-100.0, 100.0), (-100.0, 100.0));
    let physics = level.world_of(PhysMaterialId(1));
    let mut world = GameplayWorld::new();
    world.surfaces = crate::free_body::SurfaceTable::new(vec![crate::free_body::Surface {
        friction: 0.173,
        ..crate::free_body::Surface::DEFAULT
    }]);
    let report = world.spawn_records(&[puppet_record(1, Vec3::ZERO)]);
    let id = report.entities[0].1.unwrap();
    world.puppet_mut(id).unwrap().motion = Some(crate::motion::tests::walker());
    let foe = Vec3::new(90.0, 1.7, 0.0);
    let mut first = 0.0;
    for _ in 0..180 {
        let from = world.puppet(id).unwrap().position;
        world.think_ai(&physics, &[foe], &AiProfile::default(), DT);
        first = (world.puppet(id).unwrap().position - from).length() / DT;
        if first > 0.0 {
            break;
        }
    }
    let grip = 2.0 * 0.707 * 0.173;
    assert!((first - 40.0 * grip * DT).abs() < 0.02, "{first}");
    let (material, normal_y) = world.puppet(id).unwrap().ground.floor_contact().unwrap();
    assert_eq!(material, PhysMaterialId(1));
    assert!((normal_y - 1.0).abs() < 1e-3, "{normal_y}");
    assert_eq!(Ground::default().floor_contact(), None);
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
        platforms: false,
        doors: &[],
        owned: &[],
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
    // Walking asks once a tick: the floor (the walls are a sweep, not a ray).
    let before = counting.rays.get();
    for _ in 0..10 {
        let to = at + Vec3::X * 0.1;
        at = ground.resolve(&env, &LIMITS, at, to, DT);
    }
    assert_eq!(counting.rays.get() - before, 10);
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

// ---- T09-130: the hull through think_ai ---------------------------------------------------

/// A hull the tests give a puppet: 0.5 m round, 2 m tall.
fn hulled(world: &mut GameplayWorld, id: ss2_sim::EntityId) {
    world.puppet_mut(id).unwrap().hull = Hull {
        radius: 0.5,
        bottom: 0.0,
        top: 2.0,
        reach: 0.5,
    };
}

/// T09-898: whoever walks up a ramp of barrier field stands on it, and hops over a rock that lies on it as it does on the ground
/// (the hollow log of `2_5_land_of_giants`).
#[test]
fn a_puppet_on_a_ramp_of_field_hops_over_what_lies_on_it() {
    let mut level = Level::default();
    level.floor(0.0, (-100.0, 100.0), (-100.0, 100.0));
    // Across the ramp, whose height there is 3 m: 1 m over it.
    level.block(Vec3::new(6.0, -1.0, -30.0), Vec3::new(8.0, 4.0, 30.0));
    let physics = level.world();
    let mut world = GameplayWorld::new();
    let field = Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(2, "SBarrierFieldEntity")
    }
    .member("CEntity", "1", RecordValue::Int(2))
    .member("SBarrierFieldEntity", "en_bEnabled", RecordValue::Int(1));
    let report =
        world.spawn_records(&[sensing(puppet_record(1, Vec3::new(-3.0, 0.0, 0.0))), field]);
    let id = report.entities[0].1.unwrap();
    hulled(&mut world, id);
    // Up from x 0 to 20, 10 m high at the end.
    let (a, b) = (Vec3::new(0.0, 0.0, -30.0), Vec3::new(0.0, 0.0, 30.0));
    let (c, d) = (Vec3::new(20.0, 10.0, 30.0), Vec3::new(20.0, 10.0, -30.0));
    world.set_barrier_triangles(report.entities[1].1.unwrap(), vec![[a, b, c], [a, c, d]]);
    let foe = Vec3::new(18.0, 9.0, 0.0);
    let mut stood = 0;
    for _ in 0..600 {
        world.think_ai(&physics, &[foe], &AiProfile::default(), DT);
        let p = world.puppet(id).unwrap();
        let on_the_ramp = (1.0..5.0).contains(&p.position.x);
        stood += u32::from(on_the_ramp && matches!(p.ground.footing(), Footing::Standing(_)));
    }
    let p = world.puppet(id).unwrap();
    assert!(stood > 10, "it stood on the ramp: {stood}");
    assert!(p.position.x > 9.0, "it got over the rock: {:?}", p.position);
    assert!(p.ground.jumps() > 0);
}

#[test]
fn a_puppet_chasing_a_foe_behind_a_wall_stops_at_the_wall_and_slides_along_it() {
    let mut level = Level::default();
    level.floor(0.0, (-100.0, 100.0), (-100.0, 100.0));
    level.block(Vec3::new(5.0, -1.0, -3.0), Vec3::new(6.0, 4.0, 3.0));
    let physics = level.world();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[sensing(puppet_record(1, Vec3::new(0.0, 0.0, 0.5)))]);
    let id = report.entities[0].1.unwrap();
    hulled(&mut world, id);
    // The foe stands behind the wall, a little to the side: the puppet runs at the wall, then
    // slides along it and round its end.
    let foe = Vec3::new(12.0, 0.0, -1.0);
    let mut worst: f32 = 0.0;
    for _ in 0..720 {
        world.think_ai(&physics, &[foe], &AiProfile::default(), DT);
        let p = world.puppet(id).unwrap().position;
        // Inside the wall's box (grown by the radius less a hair) is never where it stands.
        let (dx, dz) = (
            (5.0 - p.x).max(p.x - 6.0).max(0.0),
            (-3.0 - p.z).max(p.z - 3.0).max(0.0),
        );
        assert!(dx.hypot(dz) > 0.4, "inside the wall at {p:?}");
        worst = worst.max(p.x);
    }
    assert!(worst > 6.0, "it got round the wall's end: {worst}");
    assert!(world.puppet(id).unwrap().ground.refused() > 0);
}

#[test]
fn a_puppet_cannot_walk_through_a_closed_door_and_walks_through_an_open_one() {
    let physics_floor = flat_level();
    let door = ss2_physics::query::DynamicCollider {
        id: ss2_physics::query::ColliderId(900),
        layers: ss2_physics::spatial::Layers::BODY,
        shape: ss2_physics::query::Shape::Box {
            half_extents: Vec3::new(0.2, 1.5, 80.0),
        },
        position: Vec3::new(6.0, 1.5, 0.0),
        material: PhysMaterialId(0),
    };
    let mut physics = {
        // The floor of `flat_level`, and the door as a moving collider.
        let mut level = Level::default();
        level.floor(0.0, (-100.0, 100.0), (-100.0, 100.0));
        level.world()
    };
    let _ = physics_floor;
    physics.set_dynamic(vec![door]);
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[sensing(puppet_record(1, Vec3::new(0.0, 0.0, 0.0)))]);
    let id = report.entities[0].1.unwrap();
    hulled(&mut world, id);
    let foe = Vec3::new(14.0, 0.0, 0.0);
    think(&mut world, &physics, foe, 4.0);
    let at = world.puppet(id).unwrap().position;
    assert!(
        at.x < 6.0 - 0.2 - 0.45,
        "stopped by the closed door: {at:?}"
    );
    // The door opens (its collider goes): the puppet goes through.
    physics.set_dynamic(Vec::new());
    think(&mut world, &physics, foe, 4.0);
    assert!(world.puppet(id).unwrap().position.x > 8.0);
}

#[test]
fn two_puppets_chasing_the_same_foe_do_not_end_up_inside_each_other() {
    let physics = flat_level();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[
        puppet_record(1, Vec3::new(0.0, 0.0, 0.0)),
        puppet_record(2, Vec3::new(0.1, 0.0, 0.05)),
        puppet_record(3, Vec3::new(0.0, 0.0, 0.2)),
    ]);
    let ids: Vec<_> = report.entities.iter().map(|e| e.1.unwrap()).collect();
    for id in &ids {
        hulled(&mut world, *id);
    }
    let foe = Vec3::new(20.0, 0.0, 0.0);
    think(&mut world, &physics, foe, 6.0);
    let spots: Vec<Vec3> = ids
        .iter()
        .map(|id| world.puppet(*id).unwrap().position)
        .collect();
    for i in 0..spots.len() {
        for j in i + 1..spots.len() {
            let gap = Vec3::new(spots[i].x - spots[j].x, 0.0, spots[i].z - spots[j].z).length();
            assert!(
                gap >= 0.85 - 0.02,
                "{i} and {j} stand {gap} m apart: {spots:?}"
            );
        }
    }
    assert!(
        spots.iter().all(|p| p.x > 5.0),
        "they all chased: {spots:?}"
    );
}

#[test]
fn the_feelers_and_the_de_blocking_get_a_puppet_round_a_post_and_their_switches_stop_that() {
    // A post (a 0.4 m square pillar) right on the line to the foe: sliding along it does not help
    // a puppet that walks at its middle.
    let mut level = Level::default();
    level.floor(0.0, (-100.0, 100.0), (-100.0, 100.0));
    level.block(Vec3::new(4.0, -1.0, -0.2), Vec3::new(4.4, 4.0, 0.2));
    let physics = level.world();
    let foe = Vec3::new(12.0, 0.0, 0.0);
    let run = |record: Record| {
        let mut world = GameplayWorld::new();
        let report = world.spawn_records(&[sensing(record)]);
        let id = report.entities[0].1.unwrap();
        hulled(&mut world, id);
        think(&mut world, &physics, foe, 8.0);
        let p = world.puppet(id).unwrap();
        (
            p.position,
            p.steer.deblock_count(),
            p.steer.feeler_count(),
            p.steer_switches,
        )
    };
    let (at, deblocks, feelers, switches) = run(puppet_record(1, Vec3::ZERO));
    assert!(switches.feelers && switches.deblocking);
    assert!(at.x > 8.0, "it got round the post: {at:?}");
    assert!(deblocks + feelers > 0, "by steering: {deblocks} {feelers}");
    let off = puppet_record(1, Vec3::ZERO)
        .member("SPuppetEntity", "en_bDisableFeelers", RecordValue::Int(1))
        .member(
            "SPuppetEntity",
            "en_bDisableDeblocking",
            RecordValue::Int(1),
        );
    let (at, deblocks, feelers, switches) = run(off);
    assert!(!switches.feelers && !switches.deblocking);
    assert!(at.x < 4.0, "it stays at the post: {at:?}");
    assert_eq!((deblocks, feelers), (0, 0));
}

/// A level whose only floor is far below, with `boxes` (centre, half extents) on the platform layer
/// as parts a mover carries (part 0, 1, ...).
fn world_with_parts(boxes: &[(Vec3, Vec3)]) -> QueryWorld {
    world_with_boxes(boxes, |i| (1 << 62) + 256 * i as u64)
}

/// The same, each box's collider id given by `id` (a breakable's boxes all carry its entity id).
fn world_with_boxes(boxes: &[(Vec3, Vec3)], id: impl Fn(usize) -> u64) -> QueryWorld {
    let mut level = Level::default();
    level.floor(-94.0, (-50.0, 50.0), (-50.0, 50.0));
    let mut world = level.world();
    let parts = boxes
        .iter()
        .enumerate()
        .map(
            |(i, &(position, half_extents))| ss2_physics::query::DynamicCollider {
                id: ss2_physics::query::ColliderId(id(i)),
                layers: Layers::PLATFORM,
                shape: ss2_physics::query::Shape::Box { half_extents },
                position,
                material: PhysMaterialId(0),
            },
        )
        .collect();
    world.set_dynamic(parts);
    world
}

/// Let a puppet whose feet are at `feet` start to fall at `x = 0` and run it for `seconds`.
fn fall_in_parts(world: &QueryWorld, feet: f32, seconds: f32) -> (Ground, Vec3) {
    let env = GroundEnv {
        physics: world,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: true,
        doors: &[],
        owned: &[],
    };
    let mut ground = Ground::default();
    let mut at = Vec3::new(0.0, feet, 0.0);
    ground.leap(at, -1.0);
    for _ in 0..(seconds / DT).round() as usize {
        at = ground.resolve(&env, &LIMITS, at, at, DT);
    }
    (ground, at)
}

#[test]
fn a_puppet_that_falls_into_a_box_of_a_part_stands_on_its_top() {
    // T09-681 (`5_4_town_sewers`, `ellenier_sewer_08`): a ledge 0.55 m tall as one box on a floor
    // slab 4 cm thick; a grunt that hopped at the thin edge ended its step with the feet 0.43 m
    // under the ledge's top, found no floor, and fell through the box and the slab to y -94.
    let ledge = (Vec3::new(0.0, -15.845, 0.0), Vec3::new(2.0, 0.275, 2.0));
    let slab = (Vec3::new(0.0, -16.15, 0.0), Vec3::new(2.0, 0.02, 2.0));
    let world = world_with_parts(&[ledge, slab]);
    let (ground, at) = fall_in_parts(&world, -16.0, 2.0);
    assert!((at.y + 15.57).abs() < 1e-3, "{at:?}");
    assert_eq!(
        ground.footing(),
        Footing::Standing(Source::Platform { part: 0 })
    );
    assert!(ground.last_fall().is_some());
}

#[test]
fn a_puppet_does_not_climb_a_box_taller_than_its_reach_nor_one_over_its_head() {
    // A wall of a part 5 m tall that the feet are inside of is no step; a box over the head (a
    // balcony) is not a floor to a body that is not inside it: both fall on to the floor below.
    let wall = (Vec3::new(0.0, -13.5, 0.0), Vec3::new(2.0, 2.5, 2.0));
    let world = world_with_parts(&[wall]);
    let (_, at) = fall_in_parts(&world, -16.0, 4.0);
    assert!(at.y < -90.0, "{at:?}");
    let balcony = (Vec3::new(0.0, -14.5, 0.0), Vec3::new(2.0, 0.25, 2.0));
    let world = world_with_parts(&[balcony]);
    let (_, at) = fall_in_parts(&world, -16.0, 4.0);
    assert!(at.y < -90.0, "{at:?}");
}

#[test]
fn a_puppet_lands_on_a_box_of_breakable_scenery_and_on_its_floor_slab() {
    // T09-681: the boxes of scenery that breaks all carry its entity's id (T09-163), and they are
    // not parts of a mover: a puppet that hops into the ledge ends on top of it, and one that
    // walks off it falls on the slab, where it stood on the mesh before.
    let ledge = (Vec3::new(-1.0, -15.845, 0.0), Vec3::new(1.0, 0.275, 2.0));
    let slab = (Vec3::new(0.0, -16.15, 0.0), Vec3::new(3.0, 0.02, 2.0));
    let world = world_with_boxes(&[ledge, slab], |_| 4);
    let (ground, at) = fall_in_parts(&world, -16.0, 2.0);
    // x = 0 is the slab, at the ledge's edge: the feet are over the slab only.
    assert!((at.y + 16.13).abs() < 1e-3, "{at:?}");
    assert_eq!(ground.footing(), Footing::Standing(Source::Collision));
    let inside = |x: f32| {
        let env = GroundEnv {
            physics: &world,
            nav: None,
            gravity: DEFAULT_GRAVITY,
            platforms: true,
            doors: &[],
            owned: &[],
        };
        let mut ground = Ground::default();
        let mut at = Vec3::new(x, -16.0, 0.0);
        ground.leap(at, -1.0);
        for _ in 0..120 {
            at = ground.resolve(&env, &LIMITS, at, at, DT);
        }
        (ground, at)
    };
    let (ground, at) = inside(-1.0);
    assert!((at.y + 15.57).abs() < 1e-3, "{at:?}");
    assert_eq!(ground.footing(), Footing::Standing(Source::Collision));
}

/// A sheet rising along +x at `degrees` from x = 0 (over a floor at y = 0 that ends there, z -20 to 20), 40 m long.
fn ramp_over_floor(degrees: f32) -> QueryWorld {
    let tan = degrees.to_radians().tan();
    let run = 40.0 / tan;
    let mut level = Level::default();
    level.floor(0.0, (-40.0, 0.0), (-20.0, 20.0));
    level.quad(
        Vec3::new(0.0, 0.0, -20.0),
        Vec3::new(0.0, 0.0, 20.0),
        Vec3::new(run, 40.0, 20.0),
        Vec3::new(run, 40.0, -20.0),
    );
    level.world()
}

/// Drop a puppet from 1 m over the face at `x` and let it be for `seconds`.
fn drop_on_ramp(world: &QueryWorld, degrees: f32, x: f32, seconds: f32) -> (Ground, Vec3) {
    let env = GroundEnv {
        physics: world,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let mut ground = Ground::default();
    let mut at = Vec3::new(x, x * degrees.to_radians().tan() + 1.0, 0.0);
    for _ in 0..(seconds / DT) as usize {
        at = ground.resolve(&env, &LIMITS, at, at, DT);
    }
    (ground, at)
}

#[test]
fn a_puppet_that_lands_on_a_face_steeper_than_its_jump_slope_slides_down_it_to_the_floor() {
    // T09-760: the original's living body has no friction (and its motor holds it only along its heading), so a
    // landing on a 73 degree face does not stay; one on a 50 degree face does.
    let steep = ramp_over_floor(73.0);
    for x in [0.5_f32, 1.5, 4.0] {
        let (ground, at) = drop_on_ramp(&steep, 73.0, x, 6.0);
        assert!(at.y.abs() < 1e-3, "from x {x}: ends at {at:?}");
        assert!(at.x < 0.0, "from x {x}: it went down the face, to {at:?}");
        assert!(matches!(ground.footing(), Footing::Standing(_)));
    }
    let gentle = ramp_over_floor(50.0);
    for x in [0.5_f32, 1.5, 4.0] {
        let (ground, at) = drop_on_ramp(&gentle, 50.0, x, 6.0);
        let face = x * 50.0_f32.to_radians().tan();
        assert!(
            (at.y - face).abs() < 1e-3,
            "stays on the 50 degree face at {at:?}"
        );
        assert!(matches!(ground.footing(), Footing::Standing(_)));
    }
    // A stronger brake (100 against gravity 30: up to 73 degrees) keeps a landing on a 65 degree face, a body without
    // a motor (a corpse) keeps one on any, and a weak brake does not slide a puppet off a face under 45 degrees.
    let sixty_five = ramp_over_floor(65.0);
    let env = GroundEnv {
        physics: &sixty_five,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    for (brake, stays) in [(100.0_f32, true), (f32::INFINITY, true), (40.0, false)] {
        let limits = Limits { brake, ..LIMITS };
        let mut ground = Ground::default();
        let mut at = Vec3::new(2.0, 2.0 * 65.0_f32.to_radians().tan() + 1.0, 0.0);
        for _ in 0..(3.0 / DT) as usize {
            at = ground.resolve(&env, &limits, at, at, DT);
        }
        assert_eq!(at.y > 4.0, stays, "brake {brake}: {at:?}");
    }
    let weak = Limits {
        brake: 5.0,
        ..LIMITS
    };
    assert!((weak.slide_cos(DEFAULT_GRAVITY) - CLIMBABLE_COS).abs() < 1e-6);
    let usual = LIMITS.slide_cos(DEFAULT_GRAVITY);
    assert!((usual.acos().to_degrees() - 53.13).abs() < 0.01, "{usual}");
}

#[test]
fn a_puppet_sliding_down_a_steep_face_that_it_cannot_leave_stands_where_it_is() {
    // T09-760's guard: a wall across the way down the face; the puppet stays on the face above it, not in the wall,
    // and does not slide for ever.
    let tan = 73.0_f32.to_radians().tan();
    let mut level = Level::default();
    level.floor(0.0, (-40.0, 0.0), (-20.0, 20.0));
    level.quad(
        Vec3::new(0.0, 0.0, -20.0),
        Vec3::new(0.0, 0.0, 20.0),
        Vec3::new(40.0 / tan, 40.0, 20.0),
        Vec3::new(40.0 / tan, 40.0, -20.0),
    );
    level.block(Vec3::new(0.2, 1.0, -20.0), Vec3::new(1.2, 8.0, 20.0));
    let world = level.world();
    let (ground, at) = drop_on_ramp(&world, 73.0, 2.5, 8.0);
    assert!(at.is_finite());
    assert!(
        (1.2..2.5).contains(&at.x) && at.y > 4.0,
        "it slid to the wall and no further: {at:?}"
    );
    assert!(
        matches!(ground.footing(), Footing::Standing(_)),
        "{:?}",
        ground.footing()
    );
}

// ---- T09-132: a door that closes on a puppet standing still ------------------------------------

#[test]
fn a_door_that_closes_on_a_standing_puppet_pushes_it_out() {
    let mut level = Level::default();
    level.floor(0.0, (-100.0, 100.0), (-100.0, 100.0));
    let mut physics = level.world();
    let env = GroundEnv {
        physics: &physics,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let hull = Hull::STAND_IN;
    let mut ground = Ground::default();
    let at = Vec3::new(0.0, 0.0, 0.0);
    // It stands and settles.
    let at = ground.resolve(&env, &LIMITS, at, at, DT);
    assert!(ground.is_settled_at(at));
    assert_eq!(ground.unwedge(&env, &LIMITS, &hull, at), None, "free");
    // A door leaf closes on it: a wall 0.4 m thick across x = 0.
    physics.set_dynamic(vec![ss2_physics::query::DynamicCollider {
        id: ss2_physics::query::ColliderId(900),
        layers: ss2_physics::spatial::Layers::BODY,
        shape: ss2_physics::query::Shape::Box {
            half_extents: Vec3::new(0.2, 1.5, 3.0),
        },
        position: Vec3::new(0.0, 1.5, 0.0),
        material: PhysMaterialId(0),
    }]);
    let env = GroundEnv {
        physics: &physics,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let free = ground
        .unwedge(&env, &LIMITS, &hull, at)
        .expect("pushed out of the door");
    assert!(free.x.abs() > 0.2, "out of the leaf's thickness: {free:?}");
    assert!(!Ground::inside(&env, &LIMITS, &hull, free));
    // It looks for its floor again from there, and is not pushed twice.
    assert_eq!(ground.footing(), Footing::Unknown);
    let settled = ground.resolve(&env, &LIMITS, free, free, DT);
    assert_eq!(settled.y, 0.0);
    assert_eq!(ground.unwedge(&env, &LIMITS, &hull, settled), None);
}

/// T09-771: a puppet nothing is free around is not searched for again every tick.
#[test]
fn a_puppet_that_cannot_be_freed_waits_before_it_is_looked_at_again() {
    let mut level = Level::default();
    level.floor(0.0, (-100.0, 100.0), (-100.0, 100.0));
    let mut physics = level.world();
    let env = GroundEnv {
        physics: &physics,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let hull = Hull::STAND_IN;
    let mut ground = Ground::default();
    let at = ground.resolve(&env, &LIMITS, Vec3::ZERO, Vec3::ZERO, DT);
    let block = |half: f32| ss2_physics::query::DynamicCollider {
        id: ss2_physics::query::ColliderId(900),
        layers: ss2_physics::spatial::Layers::BODY,
        shape: ss2_physics::query::Shape::Box {
            half_extents: Vec3::new(half, 1.5, half),
        },
        position: Vec3::new(0.0, 1.5, 0.0),
        material: PhysMaterialId(0),
    };
    // Far wider than the search reaches, then a leaf it can get out of.
    physics.set_dynamic(vec![block(5.0)]);
    let env = GroundEnv {
        physics: &physics,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    assert_eq!(ground.unwedge(&env, &LIMITS, &hull, at), None);
    physics.set_dynamic(vec![block(0.2)]);
    let env = GroundEnv {
        physics: &physics,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    assert_eq!(ground.unwedge(&env, &LIMITS, &hull, at), None, "waiting");
    let freed = (0..40).any(|_| ground.unwedge(&env, &LIMITS, &hull, at).is_some());
    assert!(freed, "looked again after the wait");
}

#[test]
fn a_puppet_in_the_air_or_somewhere_else_is_not_unwedged() {
    let mut level = Level::default();
    level.floor(0.0, (-100.0, 100.0), (-100.0, 100.0));
    let world = level.world();
    let env = GroundEnv {
        physics: &world,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let mut ground = Ground::default();
    // Never resolved: nothing is known of where it stands.
    assert_eq!(
        ground.unwedge(&env, &LIMITS, &Hull::STAND_IN, Vec3::ZERO),
        None
    );
}

/// Walks +X at 8 m/s over a ledge 2 m deep, then wishes to go +Z; the z reached after `air_ticks`
/// ticks in the air.
fn z_after_leaving_the_edge(air_ticks: usize, leap: bool) -> f32 {
    steered(air_ticks, leap, &LIMITS).0
}

/// The same for a puppet of these `limits`, and whether it is in the fall pose then.
fn steered(air_ticks: usize, leap: bool, limits: &Limits) -> (f32, bool) {
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 10.0), (-50.0, 50.0));
    level.floor(-2.0, (10.0, 60.0), (-50.0, 50.0));
    let world = level.world();
    let env = GroundEnv {
        physics: &world,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let mut ground = Ground::default();
    let mut at = Vec3::new(0.0, 0.0, 0.0);
    let mut in_air = 0;
    for _ in 0..400 {
        let wish = if in_air > 0 || ground.is_falling() {
            Vec3::Z
        } else {
            Vec3::X
        };
        if leap && at.x > 9.9 && !ground.is_falling() {
            ground.leap(at, 5.0);
        }
        let to = at + wish * 8.0 * DT;
        at = ground.resolve(&env, limits, at, to, DT);
        if ground.is_falling() {
            in_air += 1;
            if in_air > air_ticks {
                break;
            }
        }
    }
    (at.z, ground.in_fall_pose())
}

#[test]
fn a_puppet_that_walks_off_a_ledge_cannot_steer_at_first() {
    // The first 0.2 s in the air (12 ticks): it goes on straight on.
    let z = z_after_leaving_the_edge(10, false);
    assert!(z.abs() < 1e-3, "it steered at once: {z}");
}

#[test]
fn it_steers_in_the_window_of_the_air_control() {
    let z = z_after_leaving_the_edge(20, false);
    assert!(z > 0.05, "{z}");
    // With half its force: a stronger puppet turns sooner, none at once (8 ticks of 8 m/s are 1.07 m).
    let strong = Limits {
        drive: 160.0,
        ..LIMITS
    };
    let (far, _) = steered(20, false, &strong);
    assert!(far > 2.0 * z && far < 0.8, "{far} against {z}");
}

#[test]
fn the_fall_pose_waits_half_a_second_after_an_edge_and_not_after_a_leap() {
    // The ledge is 2 m deep: the fall takes 0.36 s, so the run goes on to the floor.
    assert!(!steered(5, false, &LIMITS).1);
    assert!(!steered(20, false, &LIMITS).1);
    assert!(steered(5, true, &LIMITS).1);
    let mut ground = Ground::default();
    ground.leap(Vec3::ZERO, 5.0);
    ground.carry = Some([1.0, 0.0, 0.49]);
    assert!(!ground.in_fall_pose());
    ground.carry = Some([1.0, 0.0, 0.5]);
    assert!(ground.in_fall_pose());
}

#[test]
fn a_leap_has_its_own_move_in_the_air() {
    let z = z_after_leaving_the_edge(10, true);
    assert!(z > 0.5, "a leap is steered by its move: {z}");
}

// T09-411: the water's lift on a swimmer.

const SURFACE: f32 = 4.0;

/// Water from under the floor up to [`SURFACE`] over `x0..x1`.
fn pool(world: &mut GameplayWorld, x: (f32, f32)) {
    world.insert_fluid(
        ss2_sim::EntityId::new(9_000, 0),
        crate::fluids::Fluid {
            min: Vec3::new(x.0, -5.0, -100.0),
            max: Vec3::new(x.1, SURFACE, 100.0),
            density: 1000.0,
            damping: 0.85,
        },
    );
}

/// A puppet of 100 health and a 5 s breath with the moving `abilities`, on the bed of a pool.
fn in_the_pool(abilities: u32) -> (GameplayWorld, ss2_sim::EntityId) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(1, Vec3::new(3.0, 0.0, 3.0))]);
    let id = report.entities[0].1.unwrap();
    pool(&mut world, (-100.0, 100.0));
    let puppet = world.puppet_mut(id).unwrap();
    puppet.motion = Some(Motion {
        abilities,
        ..crate::motion::tests::walker()
    });
    puppet.keep_breath = Some(5.0);
    (world, id)
}

/// The fraction of the puppet's hull under [`SURFACE`].
fn under(world: &GameplayWorld, id: ss2_sim::EntityId) -> f32 {
    let p = world.puppet(id).unwrap();
    let height = p.hull.top - p.hull.bottom;
    ((SURFACE - (p.position.y + p.hull.bottom)) / height).clamp(0.0, 1.0)
}

const FAR: Vec3 = Vec3::new(500.0, 0.0, 500.0);

/// Think with no player in the level: the puppet has nowhere to go.
fn alone(world: &mut GameplayWorld, physics: &QueryWorld, seconds: f32) {
    let profile = AiProfile::default();
    for _ in 0..(seconds / DT).round() as usize {
        world.think_ai(physics, &[], &profile, DT);
    }
}

#[test]
fn a_swimmer_on_a_deep_bed_floats_up_half_under_and_does_not_drown() {
    let physics = flat_level();
    let (mut world, id) = in_the_pool(crate::motion::MA_WALK | crate::motion::MA_SWIM);
    alone(&mut world, &physics, 20.0);
    let p = world.puppet(id).unwrap();
    assert_eq!(p.health, 100.0);
    assert!(
        (under(&world, id) - 0.5).abs() < 0.1,
        "{}",
        under(&world, id)
    );
    assert!(!p.ground.is_falling());
    assert!(p.ground.bed().unwrap().abs() < 1e-3, "{:?}", p.ground.bed());
    // It stays a swimmer while it bobs about the threshold, and it is at rest.
    let y = p.position.y;
    for _ in 0..180 {
        alone(&mut world, &physics, DT);
        let p = world.puppet(id).unwrap();
        assert_eq!(p.water_pose(), Some(crate::motion::WaterPose::Swim));
        assert!((p.position.y - y).abs() < 0.05, "{}", p.position.y);
    }
}

#[test]
fn a_puppet_that_may_not_swim_stays_on_the_bed_and_drowns() {
    let physics = flat_level();
    let (mut world, id) = in_the_pool(crate::motion::MA_WALK);
    think(&mut world, &physics, FAR, 8.0);
    let p = world.puppet(id).unwrap();
    assert!(p.position.y.abs() < 1e-3, "{}", p.position.y);
    assert!(p.health < 100.0);
}

#[test]
fn the_body_of_a_diver_killed_on_its_way_up_is_not_lifted() {
    let physics = flat_level();
    let (mut world, id) = in_the_pool(crate::motion::MA_WALK | crate::motion::MA_SWIM);
    alone(&mut world, &physics, 0.5);
    let died_at = world.puppet(id).unwrap().position.y;
    assert!(died_at > 0.1 && under(&world, id) > 0.99, "{died_at}");
    let puppet = world.puppet_mut(id).unwrap();
    puppet.health = 0.0;
    puppet.alive = false;
    assert_eq!(world.sync_deaths(), 1);
    for _ in 0..45 {
        world.think_ai(&physics, &[FAR], &AiProfile::default(), DT);
        world.tick_corpses(DT);
    }
    let body = world.corpses().next().expect("still lying").position.y;
    // A swimmer's body stays where it died (`CorpseFall::of`).
    assert!((body - died_at).abs() < 1e-3, "{body} {died_at}");
}

/// Walk a swimmer along +x for `seconds`, telling its ground about the water as the world does.
fn swim(
    world: &QueryWorld,
    ground: &mut Ground,
    mut at: Vec3,
    speed: f32,
    seconds: f32,
    water_to: f32,
) -> (Vec3, Vec<(Vec3, Footing)>) {
    let env = GroundEnv {
        physics: world,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let mut trace = Vec::new();
    for _ in 0..(seconds / DT).round() as usize {
        let ratio = if at.x < water_to {
            ((SURFACE - at.y) / 1.8).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let contact = crate::motion::FluidContact {
            ratio,
            density: 1000.0,
            afloat: matches!(ground.footing(), Footing::Floating { .. }),
        };
        ground.set_water(contact.pose().map(|pose| Immersion {
            ratio,
            density: 1000.0,
            damping: 0.85,
            diving: pose == crate::motion::WaterPose::Dive,
            rise: 3.0,
            acceleration: 10.0,
            drive: None,
            bed: None,
        }));
        at = ground.resolve(&env, &LIMITS, at, at + Vec3::X * speed * DT, DT);
        trace.push((at, ground.footing()));
    }
    (at, trace)
}

#[test]
fn a_swimmer_walks_in_from_the_shore_floats_across_and_walks_out() {
    // A dry bank at 4 down to a bed at 0 and up again.
    let mut level = Level::default();
    let p = Vec3::new;
    level.floor(4.0, (-10.0, 0.0), (-5.0, 5.0));
    level.quad(
        p(0.0, 4.0, -5.0),
        p(0.0, 4.0, 5.0),
        p(8.0, 0.0, 5.0),
        p(8.0, 0.0, -5.0),
    );
    level.floor(0.0, (8.0, 16.0), (-5.0, 5.0));
    level.quad(
        p(16.0, 0.0, -5.0),
        p(16.0, 0.0, 5.0),
        p(24.0, 4.0, 5.0),
        p(24.0, 4.0, -5.0),
    );
    level.floor(4.0, (24.0, 40.0), (-5.0, 5.0));
    let physics = level.world();
    let mut ground = Ground::default();
    let (at, trace) = swim(&physics, &mut ground, p(-4.0, 4.0, 0.0), 3.0, 11.0, 100.0);
    let middle = trace
        .iter()
        .find(|(at, _)| at.x > 12.0)
        .expect("it crosses");
    assert!(matches!(middle.1, Footing::Floating { .. }), "{middle:?}");
    assert!((middle.0.y - (SURFACE - 0.9)).abs() < 0.25, "{middle:?}");
    assert!(at.x > 27.0 && (at.y - 4.0).abs() < 1e-3, "{at:?}");
    assert!(matches!(ground.footing(), Footing::Standing(_)));
    assert!(
        trace
            .iter()
            .all(|(_, f)| !matches!(f, Footing::Falling { .. }))
    );
}

#[test]
fn a_rising_swimmer_stops_under_a_ceiling() {
    let mut level = Level::default();
    level.floor(0.0, (-10.0, 10.0), (-10.0, 10.0));
    level.floor(2.5, (-10.0, 10.0), (-10.0, 10.0));
    let physics = level.world();
    let mut ground = Ground::default();
    let (at, _) = swim(&physics, &mut ground, Vec3::ZERO, 0.0, 5.0, 100.0);
    assert!(
        at.y > 0.2 && at.y + Hull::STAND_IN.top <= 2.5 + 1e-3,
        "{at:?}"
    );
}

#[test]
fn a_swimmer_past_the_water_s_end_falls_again() {
    let mut level = Level::default();
    level.floor(0.0, (-10.0, 40.0), (-5.0, 5.0));
    let physics = level.world();
    let mut ground = Ground::default();
    let (at, _) = swim(&physics, &mut ground, Vec3::ZERO, 3.0, 8.0, 12.0);
    assert!(at.x > 20.0 && at.y.abs() < 1e-3, "{at:?}");
    assert!(matches!(ground.footing(), Footing::Standing(_)));
}

#[test]
fn a_walker_kicked_up_a_ramp_stays_on_it() {
    let physics = ramp_over_floor(27.0);
    let tan = 27.0_f32.to_radians().tan();
    let mut world = GameplayWorld::new();
    let start = Vec3::new(5.0, 5.0 * tan, 0.0);
    let report = world.spawn_records(&[puppet_record(1, start)]);
    let id = report.entities[0].1.unwrap();
    let away = Vec3::new(-30.0, 1.7, 0.0);
    world.puppet_mut(id).unwrap().passive = true;
    think(&mut world, &physics, away, 0.5);
    let before = world.puppet(id).unwrap().position;
    // A blow of 1,000 at a launch pitch of 15 degrees.
    let (sin, cos) = 15.0_f32.to_radians().sin_cos();
    world.damage_targets_mut()[0].body_kick(Vec3::new(cos, sin, 0.0) * 1000.0);
    think(&mut world, &physics, away, 3.0);
    let p = world.puppet(id).unwrap().position;
    assert!(p.x > before.x + 1.0, "{before} -> {p}");
    assert!((p.y - p.x * tan).abs() < 0.1, "on the ramp: {p}");
}

#[test]
fn a_puppet_whose_hull_reaches_below_its_origin_jumps_a_thin_fence() {
    // The original's ray down ends at the puppet's origin: one that rests above the floor, on a
    // hull that reaches below it, does not find the ground beyond the fence (T09-148).
    let mut level = Level::default();
    level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
    level.block(Vec3::new(5.0, -1.0, -50.0), Vec3::new(5.1, 1.0, 50.0));
    let physics = level.world();
    let jumps = |bottom: f32| {
        let env = GroundEnv {
            physics: &physics,
            nav: None,
            gravity: 30.0,
            platforms: false,
            doors: &[],
            owned: &[],
        };
        let hull = Hull {
            bottom,
            ..Hull::STAND_IN
        };
        let (mut ground, mut at) = (Ground::default(), Vec3::ZERO);
        for _ in 0..180 {
            let to = at + Vec3::X * 8.0 * DT;
            at = ground.resolve_with(&env, &LIMITS, Some(Walls::of(&hull)), at, to, DT);
        }
        ground.jumps()
    };
    // Within the contact's own slack it is met.
    assert_eq!(jumps(-0.01), 0);
    assert!(jumps(-0.1) >= 1);
}

#[test]
fn a_swimmer_s_way_goes_down_only_where_the_goal_is_steeply_below() {
    let from = Vec3::ZERO;
    // Below by less than 30 degrees: over the ground at the flat part of its speed.
    let shallow = Vec3::new(10.0, -2.0, 0.0);
    let (flat, vertical) = water_drive(false, from, shallow, 4.0);
    assert!(
        flat > 0.9 && flat < 1.0 && vertical == 0.0,
        "{flat} {vertical}"
    );
    // A diver goes straight at it.
    assert!(water_drive(true, from, shallow, 4.0).1 < -0.5);
    // Steeply below: a swimmer goes down too; above, only a diver goes up.
    assert!(water_drive(false, from, Vec3::new(2.0, -10.0, 0.0), 4.0).1 < -3.0);
    assert_eq!(
        water_drive(false, from, Vec3::new(2.0, 10.0, 0.0), 4.0).1,
        0.0
    );
    assert!(water_drive(true, from, Vec3::new(2.0, 10.0, 0.0), 4.0).1 > 3.0);
    assert_eq!(water_drive(true, from, from, 4.0), (1.0, 0.0));
}

#[test]
fn a_diver_goes_down_to_a_goal_below_and_stops_at_the_bed() {
    let physics = flat_level();
    let env = GroundEnv {
        physics: &physics,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let mut ground = Ground::default();
    let mut at = Vec3::new(0.0, 0.3, 0.0);
    for diving in [true, false] {
        let start = at.y;
        for _ in 0..60 {
            ground.set_water(Some(Immersion {
                ratio: 1.0,
                density: 1000.0,
                damping: 0.85,
                diving,
                rise: 3.0,
                acceleration: 20.0,
                drive: None,
                bed: None,
            }));
            ground.drive_in_water(Some(-3.0));
            at = ground.resolve(&env, &LIMITS, at, at, DT);
        }
        assert!(at.y.abs() < 1e-3, "diving {diving}: {start} -> {}", at.y);
        at.y = 0.3;
        ground = Ground::default();
    }
    // With nowhere to go a diver comes up.
    for _ in 0..30 {
        ground.set_water(Some(Immersion {
            ratio: 1.0,
            density: 1000.0,
            damping: 0.85,
            diving: true,
            rise: 3.0,
            acceleration: 20.0,
            drive: None,
            bed: None,
        }));
        at = ground.resolve(&env, &LIMITS, at, at, DT);
    }
    assert!(at.y > 1.0, "{}", at.y);
}

#[test]
fn a_diver_on_its_way_to_a_foe_above_the_water_comes_up() {
    let physics = flat_level();
    let (mut world, id) = in_the_pool(crate::motion::MA_WALK | crate::motion::MA_SWIM);
    let start = world.puppet(id).unwrap().position;
    let foe = Vec3::new(start.x + 6.0, 8.0, start.z);
    think(&mut world, &physics, foe, 1.0);
    let p = world.puppet(id).unwrap();
    assert!(p.position.y > 0.3, "{:?}", p.position);
}

/// A patrol to its only marker, 20 m on, through a narrow passage that ends at a wall `short` metres before it,
/// with a pit before the wall too deep to jump out of and hardly wider than the walker; it brakes by 8 m/s², so
/// from 8 m/s within 4 m. Returns whether it still patrols.
fn patrol_at_a_wall(short: f32) -> (bool, Vec3) {
    let mut level = Level::default();
    let p = Vec3::new;
    let x = 20.0 - short;
    let (edge, half) = (x - 1.1, 0.6);
    level.floor(0.0, (-10.0, edge), (-half, half));
    level.floor(-2.5, (edge, x), (-half, half));
    for (from, to, top) in [
        ((x, -half), (x, half), 4.0),
        ((x, half), (-10.0, half), 4.0),
        ((-10.0, half), (-10.0, -half), 4.0),
        ((-10.0, -half), (x, -half), 4.0),
        ((edge, half), (edge, -half), 0.0),
    ] {
        level.quad(
            p(from.0, -2.5, from.1),
            p(to.0, -2.5, to.1),
            p(to.0, top, to.1),
            p(from.0, top, from.1),
        );
    }
    let physics = level.world();
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(1, Vec3::ZERO)]);
    let id = report.entities[0].1.unwrap();
    let marker = ss2_sim::EntityId::new(1001, 0);
    world.insert_marker(
        marker,
        crate::markers::PathMarker {
            position: Vec3::new(20.0, 0.0, 0.0),
            rotation: ss2_core::math::Quat::IDENTITY,
            next: None,
            back: None,
            number: 7001,
        },
    );
    let mut motion = crate::motion::tests::walker();
    if let Some(land) = motion.environments[0].as_mut() {
        land.deceleration = 8.0;
    }
    let puppet = world.puppet_mut(id).unwrap();
    puppet.motion = Some(motion);
    puppet.patrol.auto_patrol = true;
    let profile = AiProfile::default();
    for _ in 0..600 {
        world.think_ai(&physics, &[], &profile, DT);
    }
    let puppet = world.puppet(id).unwrap();
    (puppet.patrol.is_patrolling(), puppet.position)
}

#[test]
fn a_patrol_held_back_within_its_braking_distance_has_arrived() {
    let (patrols, at) = patrol_at_a_wall(1.0);
    assert!(at.x < 19.0 && at.x > 16.0, "{at:?}");
    assert!(!patrols, "{at:?}");
}

#[test]
fn a_patrol_held_back_short_of_its_braking_distance_never_arrives() {
    let (patrols, at) = patrol_at_a_wall(9.0);
    assert!(at.x < 11.0, "{at:?}");
    assert!(patrols, "{at:?}");
}

/// A diver walking a patrol to a marker on the bed, 20 m on.
fn diver_to_a_marker(idle: bool) -> Vec3 {
    let physics = flat_level();
    let (mut world, id) = in_the_pool(crate::motion::MA_WALK | crate::motion::MA_SWIM);
    let start = world.puppet(id).unwrap().position;
    let marker = ss2_sim::EntityId::new(1001, 0);
    world.insert_marker(
        marker,
        crate::markers::PathMarker {
            position: Vec3::new(start.x + 20.0, 0.0, start.z),
            rotation: ss2_core::math::Quat::IDENTITY,
            next: None,
            back: None,
            number: 7001,
        },
    );
    let puppet = world.puppet_mut(id).unwrap();
    puppet.patrol.auto_patrol = true;
    puppet.patrol.disable_stop_before_patrol = true;
    if idle {
        puppet.patrol.auto_patrol = false;
    }
    alone(&mut world, &physics, 2.0);
    world.puppet(id).unwrap().position
}

#[test]
fn a_diver_sent_to_a_marker_on_the_bed_stays_down_and_goes_to_it() {
    let at = diver_to_a_marker(false);
    assert!(at.x > 5.0 && at.y < 0.3, "{at:?}");
    // With nowhere to go it comes up instead.
    let idle = diver_to_a_marker(true);
    assert!(idle.y > 0.3, "{idle:?}");
}

#[test]
fn a_swimmer_at_the_surface_dives_for_a_foe_steeply_below() {
    let physics = flat_level();
    let (mut world, id) = in_the_pool(crate::motion::MA_WALK | crate::motion::MA_SWIM);
    alone(&mut world, &physics, 20.0);
    let start = world.puppet(id).unwrap().position;
    assert!(start.y > 0.5, "it floats: {start:?}");
    let foe = Vec3::new(start.x + 5.0, 0.0, start.z);
    let mut lowest = start.y;
    for _ in 0..240 {
        think(&mut world, &physics, foe, DT);
        let p = world.puppet(id).unwrap();
        lowest = lowest.min(p.position.y);
    }
    let p = world.puppet(id).unwrap();
    assert!(
        lowest < start.y - 0.3,
        "{start:?} {lowest} {:?} {:?} {:?}",
        p.position,
        p.blackboard.foe,
        p.water_pose()
    );
}

/// What an undriven diver keeps of 8 metres per second down after one second in ticks of `dt`.
fn diver_speed_after_a_second(damping: f32, ratio: f32, dt: f32) -> f32 {
    let physics = flat_level();
    let env = GroundEnv {
        physics: &physics,
        nav: None,
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let mut ground = Ground {
        footing: Footing::Floating { speed: -8.0 },
        at: Some(Vec3::new(0.0, 100.0, 0.0)),
        ..Ground::default()
    };
    let mut at = Vec3::new(0.0, 100.0, 0.0);
    for _ in 0..(1.0 / dt).round() as usize {
        ground.set_water(Some(Immersion {
            ratio,
            density: 1000.0,
            damping,
            diving: true,
            rise: 0.0,
            acceleration: 0.0,
            drive: None,
            bed: None,
        }));
        at = ground.resolve(&env, &LIMITS, at, at, dt);
    }
    match ground.footing() {
        Footing::Floating { speed } => speed,
        other => panic!("{other:?}"),
    }
}

// T07-095: the fluid's factor on a floating body.
#[test]
fn a_fluid_takes_its_own_share_of_a_diver_s_speed_at_any_tick_rate() {
    for dt in [1.0 / 30.0, 1.0 / 120.0] {
        let water = diver_speed_after_a_second(0.85, 1.0, dt);
        assert!((water + 8.0 * (-0.85_f32).exp()).abs() < 1e-3, "{water}");
        let thick = diver_speed_after_a_second(1.25, 1.0, dt);
        assert!((thick + 8.0 * (-1.25_f32).exp()).abs() < 1e-3, "{thick}");
    }
}

#[test]
fn a_corpse_thrown_under_water_is_slowed_by_it() {
    let physics = flat_level();
    let thrown = |water: (f32, f32)| {
        let mut world = GameplayWorld::new();
        let report = world.spawn_records(&[puppet_record(1, Vec3::new(3.0, 0.0, 3.0))]);
        let id = report.entities[0].1.unwrap();
        pool(&mut world, water);
        let puppet = world.puppet_mut(id).unwrap();
        puppet.motion = Some(crate::motion::tests::walker());
        crate::projectile::DamageTarget::receive_damage(
            puppet,
            crate::projectile::DamageHit {
                impulse: Some(Vec3::new(2_000.0, 500.0, 0.0)),
                amount: 1_000.0,
                damage_type: crate::projectile::DamageType::Explosion,
                dealer: crate::play::PLAYER_TARGET,
                direction: Vec3::X,
                point: Vec3::ZERO,
            },
        );
        world.sync_deaths();
        for _ in 0..240 {
            world.step_corpses(&physics, DT);
        }
        world.corpses().next().expect("a body").position.x
    };
    let (dry, wet) = (thrown((500.0, 600.0)), thrown((-100.0, 100.0)));
    assert!(wet < dry - 0.1, "wet {wet}, dry {dry}");
}

// T09-148: a mover's part and a door are jumped onto as the static level is, another moving box
// is not.
#[test]
fn a_puppet_jumps_onto_a_mover_s_part_and_a_door_and_not_onto_a_prop() {
    for (id, jumps) in [(1u64 << 62, 1), (901, 1), (902, 1), (900, 0)] {
        let mut level = Level::default();
        level.floor(0.0, (-50.0, 50.0), (-50.0, 50.0));
        let mut world = level.world();
        world.set_dynamic(vec![ss2_physics::query::DynamicCollider {
            id: ss2_physics::query::ColliderId(id),
            layers: Layers::PLATFORM,
            shape: ss2_physics::query::Shape::Box {
                half_extents: Vec3::new(5.0, 0.5, 40.0),
            },
            position: Vec3::new(10.0, 0.5, 0.0),
            material: PhysMaterialId(0),
        }]);
        let env = GroundEnv {
            physics: &world,
            nav: None,
            gravity: DEFAULT_GRAVITY,
            platforms: true,
            doors: &[901],
            // T09-898: scenery that can break carries its entity's collider.
            owned: &[(902, 0)],
        };
        let mut ground = Ground::default();
        let mut at = Vec3::ZERO;
        for _ in 0..90 {
            at = ground.resolve(&env, &LIMITS, at, at + Vec3::X * 8.0 * DT, DT);
        }
        assert_eq!(ground.jumps(), jumps, "collider {id}: {at:?}");
        assert_eq!(at.x > 6.0, jumps == 1, "collider {id}: {at:?}");
    }
}

#[test]
fn a_puppet_on_a_slowing_floor_chases_slower() {
    let walked = |multiplier: f32| {
        let mut level = Level::default();
        level.floor(0.0, (-100.0, 100.0), (-100.0, 100.0));
        let physics = level.world();
        let mut world = GameplayWorld::new();
        let report = world.spawn_records(&[puppet_record(1, Vec3::new(-40.0, 0.0, 0.0))]);
        let id = report.entities[0].1.unwrap();
        world.surfaces =
            crate::free_body::SurfaceTable::new(vec![crate::free_body::Surface::DEFAULT])
                .with_speeds(vec![crate::free_body::MaterialSpeed {
                    multiplier,
                    players_only: false,
                }]);
        for _ in 0..180 {
            world.step_material_damage(&[], DT, &|_| Some(PhysMaterialId(1)));
            think(&mut world, &physics, Vec3::new(40.0, 1.7, 0.0), DT);
        }
        world.puppet(id).unwrap().position.x + 40.0
    };
    let (plain, slowed) = (walked(1.0), walked(0.5));
    assert!(plain > 1.0 && slowed < plain * 0.65, "{slowed} of {plain}");
}
