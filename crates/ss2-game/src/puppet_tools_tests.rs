use std::sync::Arc;

use ss2_core::math::{Quat, Vec3};

use super::*;
use crate::hull::part_id;

fn spec(path: &str, limb: &str) -> Arc<ToolSpec> {
    Arc::new(test_spec(path, limb))
}

#[test]
fn a_tool_is_named_by_its_file() {
    assert_eq!(
        tool_id("Content/SeriousSam2/Databases/Tools/NeanderthalShield.ctl"),
        "NeanderthalShield"
    );
    assert_eq!(tool_id("Shells_L.ctl"), "Shells_L");
}

#[test]
fn a_tool_pushes_the_tool_of_its_limb_out_but_not_one_on_its_way_out() {
    let mut held = HeldTools::default();
    assert!(held.take(spec("a.ctl", "RightHand"), ToolState::Drawn));
    assert!(held.take(spec("b.ctl", "LeftHand"), ToolState::Drawn));
    // The same tool again: nothing.
    assert!(!held.take(spec("A.ctl", "RightHand"), ToolState::ReadyToDraw));
    assert!(held.take(spec("c.ctl", "RightHand"), ToolState::ReadyToDraw));
    let paths: Vec<&str> = held.tools.iter().map(|t| t.spec.path.as_str()).collect();
    assert_eq!(paths, ["b.ctl", "c.ctl"]);
    held.get_mut("c.ctl").unwrap().state = ToolState::ReadyToThrow {
        target: None,
        description: None,
    };
    // A tool leaving the hand stays until it is gone, and the same tool may be drawn again.
    assert!(held.take(spec("c.ctl", "RightHand"), ToolState::ReadyToDraw));
    assert_eq!(held.tools.len(), 3);
    assert_eq!(held.get("c.ctl").unwrap().state, ToolState::ReadyToDraw);
}

#[test]
fn a_tool_grows_over_its_draw_period_from_the_event() {
    let tool = HeldTool::new(
        spec("a.ctl", "RightHand"),
        ToolState::Drawing {
            event: 60,
            period: 0.5,
        },
    );
    assert_eq!(tool.size(30, 60), 0.0);
    assert_eq!(tool.size(60, 60), 0.0);
    assert!((tool.size(75, 60) - 0.5).abs() < 1e-6);
    assert_eq!(tool.size(200, 60), 1.0);
    let drawn = HeldTool::new(spec("a.ctl", "RightHand"), ToolState::Drawn);
    assert_eq!(drawn.size(0, 60), 1.0);
}

fn shielded() -> HeldTools {
    let mut held = HeldTools {
        loadout: Some(Arc::new(Loadout {
            mounted: vec![Arc::new(ToolSpec {
                health: 40,
                ..test_spec("Tools/NeanderthalShield.ctl", "LeftHand")
            })],
            shields: vec![
                Shield {
                    tool: "NeanderthalShield".into(),
                    part: part_id("L_Hand"),
                },
                Shield {
                    tool: String::new(),
                    part: part_id("Door_Left"),
                },
            ],
            throws: Vec::new(),
        })),
        ..HeldTools::default()
    };
    held.mount();
    held
}

#[test]
fn a_shield_soaks_its_health_and_is_thrown_when_it_is_gone() {
    // Test vector 3 of `docs/re/puppet-tools.md`.
    let mut held = shielded();
    assert!(held.shield_soaks(part_id("l_hand"), 25.0));
    assert_eq!(held.tools[0].health, 15);
    assert_eq!(held.tools[0].state, ToolState::Drawn);
    assert!(held.shield_soaks(part_id("L_Hand"), 25.0));
    assert!(held.tools[0].health < 1);
    assert!(held.tools[0].leaving());
    // Another part or no part; armour of its own takes every hit (T09-020g).
    assert!(!held.shield_soaks(part_id("Head"), 25.0));
    assert!(!held.shield_soaks(0, 25.0));
    assert!(held.shield_soaks(part_id("Door_Left"), 25.0));
    assert!(held.has_shields() && held.has_armour());
    assert!(!HeldTools::default().has_armour());
    // Once the shield is out of the hand the hand is hit.
    held.tools.clear();
    assert!(!held.shield_soaks(part_id("L_Hand"), 25.0));
}

#[test]
fn a_random_launch_is_within_the_tool_s_ranges_in_its_frame() {
    let launch = LaunchVelocities {
        min_velocity: 5.0,
        max_velocity: 10.0,
        min_heading: -10.0,
        max_heading: 10.0,
        min_pitch: 30.0,
        max_pitch: 60.0,
        ..test_spec("", "").launch
    };
    for seed in 0..20 {
        let (v, _) = random_launch(&launch, Quat::IDENTITY, &mut Rolls::seeded(seed));
        let speed = v.length();
        assert!((5.0..=10.0).contains(&speed), "{speed}");
        let pitch = (v.y / speed).asin().to_degrees();
        assert!((29.9..=60.1).contains(&pitch), "{pitch}");
        // Forward is -Z.
        assert!(v.z < 0.0);
    }
    // Turned with the frame: a half turn about Y throws towards +Z.
    let (v, _) = random_launch(
        &launch,
        Quat::from_rotation_y(std::f32::consts::PI),
        &mut Rolls::seeded(1),
    );
    assert!(v.z > 0.0);
    let (a, _) = random_launch(&launch, Quat::IDENTITY, &mut Rolls::seeded(7));
    let (b, _) = random_launch(&launch, Quat::IDENTITY, &mut Rolls::seeded(7));
    assert_eq!(a, b);
    let _ = Vec3::ZERO;
}

/// Data-gated: the neanderthal's file mounts its shield and club (40 health, 5 s debris, thrown
/// when it dies) and covers its left hand with the shield, which its model has as a part; a
/// Simba throws with its own `ThrowItem`; the Simba's draw and throw terms have their events.
#[test]
fn the_neanderthal_and_the_simba_of_the_data() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut read = |path: &str| ToolSpec::read(&vfs, path).map(Arc::new);
    let loadout = Loadout::read(
        &vfs,
        "Content/SeriousSam2/Databases/Puppets/Enemies/Neanderthal.ep",
        &mut read,
    )
    .unwrap();
    let ids: Vec<&str> = loadout.mounted.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(ids, ["NeanderthalShield", "NeanderthalClub"]);
    for tool in &loadout.mounted {
        assert_eq!(tool.health, 40);
        assert!(tool.thrown_when_owner_dies);
        assert_eq!(tool.creator, ToolCreator::Debris { life: 5.0 });
    }
    assert_eq!(loadout.mounted[0].throw, "Body_ThrowShield");
    assert_eq!(
        loadout.shields,
        [Shield {
            tool: "NeanderthalShield".into(),
            part: part_id("L_Hand"),
        }]
    );
    let model = "Content/SeriousSam2/Models/Enemies/Primitive/Primitive.mdl";
    let bytes = vfs.read(&ss2_vfs::VfsPath::new(model).unwrap()).unwrap();
    let file = |path: &str| vfs.read(&ss2_vfs::VfsPath::new(path).ok()?).ok();
    let solids = crate::hull::primitives_from_model(&bytes, &file);
    assert!(solids.iter().any(|s| s.part == part_id("L_Hand")));
    let clips = crate::model_clips::ModelClips::load(&vfs, model).unwrap();
    let (shield_throw, _) = clips.clip_info("Body_ThrowShield").unwrap();
    assert!(
        shield_throw
            .blasts
            .iter()
            .any(|e| e.kind == crate::model_clips::BlastKind::DetachTool)
    );

    let simba = Loadout::read(
        &vfs,
        "Content/SeriousSam2/Databases/Puppets/NPCs/Simba_Male.ep",
        &mut read,
    )
    .unwrap();
    assert!(simba.throws.iter().any(|(n, _)| n == "ThrowItem"));
    let clips = crate::model_clips::ModelClips::load(
        &vfs,
        "Content/SeriousSam2/Models/Npcs/Simbas/Male01.mdl",
    )
    .unwrap();
    let draw = &clips.resolve("Draw").alternatives[0];
    let event = draw
        .blasts
        .iter()
        .find(|e| e.kind == crate::model_clips::BlastKind::DrawTool)
        .unwrap();
    assert!(event.period > 0.0);
    // The store event of the same clip fires only played backwards.
    assert!(
        !draw
            .blasts
            .iter()
            .any(|e| e.kind == crate::model_clips::BlastKind::StoreTool)
    );
    let throw = &clips.resolve("Throw").alternatives[0];
    let detach = throw
        .blasts
        .iter()
        .find(|e| e.kind == crate::model_clips::BlastKind::DetachTool)
        .unwrap();
    assert!(detach.place("Hands").is_some());
}
