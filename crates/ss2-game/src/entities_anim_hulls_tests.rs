use std::sync::Arc;

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_render_api::skinning::{BoneTransform, SkeletonBone, SkeletonData};
use ss2_sim::record::{Record, RecordMember, RecordValue};
use ss2_world::scene::{AnimKey, BoneTrack, SkeletalAnimation};

use super::{BoneHulls, MacroAnimMode, Rig, posed_hull_candidates};
use crate::prop_hulls::{HullKind, TemplateHull};

/// A frame and a leaf whose clip `Open` slides it 4 m along +X in one second.
fn door() -> BoneHulls {
    let bone = |id: u32| SkeletonBone {
        id,
        parent: id.checked_sub(1),
        rest: BoneTransform::IDENTITY,
        inverse_bind: Mat4::IDENTITY,
    };
    let skeleton = SkeletonData::new(vec![bone(0), bone(1)])
        .unwrap()
        .with_bone_names(["Frame", "Left"])
        .unwrap();
    let key = |time: f32, x: f32| AnimKey {
        time,
        value: [x, 0.0, 0.0],
    };
    let open = SkeletalAnimation {
        name: "Open".into(),
        duration: 1.0,
        tracks: vec![BoneTrack {
            bone: 1,
            translations: vec![key(0.0, 0.0), key(1.0, 4.0)],
            rotations: Vec::new(),
        }],
    };
    let hull = |part: &str, x: f32| TemplateHull {
        kind: HullKind::Box { half: Vec3::ONE },
        position: Vec3::new(x, 1.0, 0.0),
        rotation: Quat::IDENTITY,
        part: part.to_string(),
        body: true,
        hinged: false,
    };
    BoneHulls {
        rig: Arc::new(Rig {
            skeleton,
            animations: vec![open],
        }),
        hulls: vec![(Some(0), hull("Frame", -3.0)), (Some(1), hull("Left", 0.0))],
    }
}

fn at(door: &BoneHulls, clip: Option<(&str, f32, MacroAnimMode)>) -> Vec<Vec3> {
    let placed = Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0));
    door.colliders(placed, clip, 100)
        .iter()
        .map(|c| c.position)
        .collect()
}

#[test]
fn a_leaf_s_hull_follows_its_bone_and_the_frame_stays() {
    let door = door();
    let shut = [Vec3::new(7.0, 1.0, 0.0), Vec3::new(10.0, 1.0, 0.0)];
    let open = [Vec3::new(7.0, 1.0, 0.0), Vec3::new(14.0, 1.0, 0.0)];
    assert_eq!(at(&door, None), shut);
    // Held where the clip ends, however long after it.
    assert_eq!(at(&door, Some(("open", 9.0, MacroAnimMode::Stay))), open);
    assert_eq!(at(&door, Some(("Open", 0.0, MacroAnimMode::Stay))), shut);
    // Played once, the bind pose again after its end.
    assert_eq!(at(&door, Some(("Open", 9.0, MacroAnimMode::Once))), shut);
    // A clip the model does not have moves nothing.
    assert_eq!(at(&door, Some(("Close", 0.5, MacroAnimMode::Stay))), shut);
}

/// T09-275: the hulls of a placement the level configures a clip for start in that clip, where the
/// placement's hulls move with its animation.
#[test]
fn a_configured_clip_poses_the_hulls_only_where_they_move_with_the_animation() {
    let placed = |serial: i64, clip: &str, moves: i64| Record {
        id: u32::try_from(serial).unwrap(),
        class: "CStaticModelEntity".into(),
        members: vec![
            RecordMember::new("CEntity", "1", RecordValue::Int(serial)),
            RecordMember::new("CStaticModelEntity", "20", RecordValue::Text(clip.into())),
            RecordMember::new(
                "CStaticModelEntity",
                "en_bMoveHulls",
                RecordValue::Int(moves),
            ),
        ],
        ..Record::default()
    };
    let records = [placed(1, "Down", 1), placed(2, "Down", 0), placed(3, "", 1)];
    assert_eq!(
        posed_hull_candidates(&records)
            .into_iter()
            .collect::<Vec<_>>(),
        [1]
    );
}

#[test]
fn a_looped_clip_of_no_length_poses_without_dividing_by_it() {
    let mut door = door();
    let rig = Arc::get_mut(&mut door.rig).unwrap();
    rig.animations[0].duration = 0.0;
    rig.animations[0].tracks[0].translations.truncate(1);
    rig.animations[0].tracks[0].translations[0].value = [4.0, 0.0, 0.0];
    let posed = at(&door, Some(("Open", 2.0, MacroAnimMode::Loop)));
    assert_eq!(posed[1], Vec3::new(14.0, 1.0, 0.0));
}

/// `rig` as a save has it, and as 0.1.1, which knows no channels, reads that: without the member it does not know.
fn saved(rig: &Rig) -> (Vec<u8>, Vec<u8>) {
    let bytes = rmp_serde::to_vec_named(rig).unwrap();
    let mut whole: rmpv::Value = rmpv::decode::read_value(&mut &*bytes).unwrap();
    let member = |value: &mut rmpv::Value, name: &str| -> Vec<(rmpv::Value, rmpv::Value)> {
        let rmpv::Value::Map(pairs) = value else {
            panic!("a rig is written by names")
        };
        let at = pairs.iter().position(|(k, _)| k.as_str() == Some(name));
        let rmpv::Value::Map(pairs) = &mut pairs[at.unwrap()].1 else {
            panic!("{name} is written by names")
        };
        pairs.retain(|(k, _)| k.as_str() != Some("channels"));
        pairs.clone()
    };
    assert_eq!(member(&mut whole, "skeleton").len(), 4, "what 0.1.1 has");
    let mut older = Vec::new();
    rmpv::encode::write_value(&mut older, &whole).unwrap();
    (bytes, older)
}

/// T04-166: a save holds the skeletons and clips of doors and movers, never a pose; a pose is made from the two each time.
/// So a save of 0.1.1 is read as before, and one of this build by 0.1.1, also when a clip moves a shape of the mesh.
#[test]
fn a_saved_rig_goes_between_builds_with_channels_and_without() {
    let plain = door();
    let open = |rig: Rig| {
        let door = BoneHulls {
            rig: Arc::new(rig),
            hulls: plain.hulls.clone(),
        };
        at(&door, Some(("Open", 9.0, MacroAnimMode::Stay)))
    };
    let wanted = at(&plain, Some(("Open", 9.0, MacroAnimMode::Stay)));
    // Every rig of the retail game: the same bytes as those of 0.1.1.
    let (now, then) = saved(&plain.rig);
    assert_eq!(now, then);
    assert_eq!(open(rmp_serde::from_slice(&then).unwrap()), wanted);
    // A mod's door with a shape: 0.1.1 has a clip with a track more than the skeleton has bones.
    let mut animations = plain.rig.animations.clone();
    let track = animations[0].tracks[0].clone();
    animations[0].tracks.push(BoneTrack { bone: 2, ..track });
    let shaped = Rig {
        skeleton: (plain.rig.skeleton.clone().with_channels(["morph.Eye"])).unwrap(),
        animations,
    };
    let (now, then) = saved(&shaped);
    assert_ne!(now, then);
    for (bytes, transforms) in [(now, 3), (then, 2)] {
        let rig: Rig = rmp_serde::from_slice(&bytes).unwrap();
        let pose = rig.animations[0].local_pose_once(&rig.skeleton, 1.0);
        assert_eq!(pose.len(), transforms);
        assert_eq!(
            rig.skeleton.model_transforms(&pose).unwrap().len(),
            transforms
        );
        assert_eq!(open(rig), wanted);
    }
}
