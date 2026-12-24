//! Data-gated (skips without `SS2_DATA_DIR`): what the original's characters climb, measured in
//! the four shipped demos (roadmap T09-134).
//!
//! The demos record where the original's players and puppets stood about 50 times a second. A
//! legged character has no step-up of its own in the original: what it gets onto it **jumps**
//! onto (`ss2_game::ground`, the auto-jump). The recorded tracks show it: every take-off from the
//! ground is a ballistic arc in a gravity of 30 m/s2; the full jumps that land where they took off
//! (15: the player, a lizard, two kamikazes, an NPC) peak 1.56 to 1.76 m up (a jump of 10 m/s
//! reaches 1.67 m; the NPC's 2.04 m is an 11 m/s jump), and the hops onto a kerb or a step in
//! front (7, 0.15 to 0.30 m: the player and an NPC) peak at about the step's top (the original
//! aims at the top it finds with 1.1 times the speed that reaches it). No place in the four demos
//! shows a character walking up a face higher than 0.1 m without a jump. Run with `--nocapture`
//! for the list.

use ss2_core::math::Vec3;
use ss2_format_dem::Demo;
use ss2_format_dem::timeline::Timeline;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};
use ss2_vfs::VfsPath;
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};

const GRAVITY: f32 = 30.0;

fn floor_at<S: SpatialQuery>(physics: &S, at: Vec3, filter: &QueryFilter) -> Option<f32> {
    let ray = Ray::new(Vec3::new(at.x, at.y + 0.6, at.z), Vec3::NEG_Y)?;
    physics.raycast(&ray, 30.0, filter).map(|h| h.point.y)
}

/// A take-off: the character stood on the floor and rose faster than 2 m/s.
struct Jump {
    who: String,
    at: Vec3,
    speed: f32,
    peak: f32,
    landed: f32,
    /// The nearest face ahead at 0.1 m over the feet, metres.
    face: Option<f32>,
    /// The mean horizontal speed in the air and on the ground in the half second before, m/s.
    flight: f32,
    run_up: f32,
    /// How far the player stood at the take-off, and the angle between the flight and the way
    /// to him, degrees.
    player: Option<(f32, f32)>,
}

#[test]
fn the_originals_characters_jump_onto_what_they_climb() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let filter = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    let mut jumps = Vec::new();
    for demo_name in ["Demo_0001", "Demo_0002", "Demo_0003", "Demo_0006"] {
        let path = dir
            .join("Content/SeriousSam2/Demos")
            .join(format!("{demo_name}.dem"));
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let demo = Demo::from_bytes(&bytes).unwrap();
        let timeline = Timeline::build(&demo);
        let wld = VfsPath::new(demo.world().unwrap()).unwrap();
        let options = LoadOptions {
            max_texture_size: 4,
            ..LoadOptions::default()
        };
        let scene = load_level(&vfs, &wld, &options, &mut |_| {}).unwrap();
        let physics = build_static(&scene).unwrap();
        let player = timeline
            .puppets()
            .find(|r| r.role() == ss2_format_dem::timeline::Role::Player);
        for record in timeline.puppets() {
            let who = format!(
                "{demo_name} {}",
                record
                    .params
                    .as_deref()
                    .unwrap_or("")
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
            );
            let track = &record.track;
            let at = |i: usize| Vec3::from(track[i].1);
            let time = |i: usize| timeline.seconds(track[i].0) as f32;
            let grounded = |i: usize| {
                floor_at(&physics, at(i), &filter).is_some_and(|f| (at(i).y - f).abs() < 0.08)
            };
            let mut i = 0;
            while i + 1 < track.len() {
                let dt = time(i + 1) - time(i);
                let rise = (at(i + 1).y - at(i).y) / dt.max(1e-3);
                if dt > 0.3 || rise <= 2.0 || !grounded(i) {
                    i += 1;
                    continue;
                }
                // The arc up to the landing: the first sample on the floor going down.
                let mut j = i + 1;
                let mut peak = at(i).y;
                while j < track.len()
                    && time(j) - time(i) < 3.0
                    && !(grounded(j) && at(j).y <= at(j - 1).y + 1e-3)
                {
                    peak = peak.max(at(j).y);
                    j += 1;
                }
                let end = j.min(track.len() - 1);
                // The first sample's mean speed, corrected to the take-off for gravity.
                let speed = rise + 0.5 * GRAVITY * dt;
                let direction = Vec3::new(at(i + 1).x - at(i).x, 0.0, at(i + 1).z - at(i).z)
                    .try_normalize()
                    .unwrap_or(Vec3::X);
                let face = Ray::new(at(i) + Vec3::Y * 0.1, direction)
                    .and_then(|ray| physics.raycast(&ray, 2.0, &filter))
                    .map(|h| h.distance);
                let flat = |a: Vec3, b: Vec3| Vec3::new(b.x - a.x, 0.0, b.z - a.z);
                let flight = flat(at(i), at(end)).length() / (time(end) - time(i)).max(1e-3);
                let before = (0..i).rev().find(|&b| time(i) - time(b) >= 0.5);
                let run_up =
                    before.map_or(0.0, |b| flat(at(b), at(i)).length() / (time(i) - time(b)));
                let to_player = player
                    .and_then(|p| p.position_at(track[i].0))
                    .map(|p| flat(at(i), Vec3::from(p)))
                    .filter(|_| record.role() != ss2_format_dem::timeline::Role::Player)
                    .map(|to| {
                        let angle = flat(at(i), at(end))
                            .normalize_or_zero()
                            .dot(to.normalize_or_zero());
                        (to.length(), angle.clamp(-1.0, 1.0).acos().to_degrees())
                    });
                jumps.push(Jump {
                    flight,
                    run_up,
                    player: to_player,
                    who: who.clone(),
                    at: at(i),
                    speed,
                    peak: peak - at(i).y,
                    landed: at(end).y - at(i).y,
                    face,
                });
                i = end.max(i + 1);
            }
        }
    }
    let (mut full, mut hops) = (0, 0);
    for jump in &jumps {
        let kind = if jump.peak > 1.4 && jump.landed.abs() < 0.3 {
            full += 1;
            "full jump"
        } else if (0.1..0.5).contains(&jump.landed) && jump.face.is_some_and(|d| d < 1.5) {
            hops += 1;
            "hop onto a step"
        } else {
            "other"
        };
        eprintln!(
            "{} at ({:.1}, {:.2}, {:.1}): {kind}, first sample {:.1} m/s up, peaks {:+.2} m, lands {:+.2} m, face ahead at 0.1 m: {:?}, \
             {:.1} m/s in the air after {:.1} m/s, player (metres, degrees off): {:?}",
            jump.who,
            jump.at.x,
            jump.at.y,
            jump.at.z,
            jump.speed,
            jump.peak,
            jump.landed,
            jump.face,
            jump.flight,
            jump.run_up,
            jump.player
        );
        match kind {
            // A full jump that lands where it took off: the height of a 10 or 11 m/s jump (1.67
            // or 2.02 m).
            "full jump" => assert!(
                (1.4..=2.1).contains(&jump.peak),
                "{} at {:?}: {} m",
                jump.who,
                jump.at,
                jump.peak
            ),
            // A hop onto a step in front: the jump reaches about the step's top (the original
            // aims at the top found times 1.1 in speed, 1.21 in height; the top it found is
            // where its look-ahead ray fell, not always where it landed).
            "hop onto a step" => {
                let over = (jump.peak / jump.landed).sqrt();
                assert!(
                    (0.95..=1.35).contains(&over),
                    "{} at {:?}: peaks {} m for a {} m step",
                    jump.who,
                    jump.at,
                    jump.peak,
                    jump.landed
                );
            }
            _ => {}
        }
    }
    eprintln!(
        "{} take-offs: {full} full jumps, {hops} hops onto a step",
        jumps.len()
    );
    assert!(full >= 10, "{full} full jumps");
    assert!(hops >= 3, "{hops} hops onto a step");
}
