//! Unit tests for [`super`]: the pose of the bones that carry hulls comes from the clips, with no
//! drawn model.

use super::*;
use ss2_core::math::{Quat, Vec3};
use ss2_format_ans::{Key, RotationTrack, TranslationTrack};
use ss2_render_api::skinning::SkeletonBone;

/// A root bone and an arm bone a metre above it.
fn skeleton() -> SkeletonData {
    SkeletonData::new(vec![
        SkeletonBone::at_rest(1, None, BoneTransform::IDENTITY, Mat4::IDENTITY),
        SkeletonBone::at_rest(
            2,
            Some(1),
            BoneTransform::new(Quat::IDENTITY, Vec3::Y),
            Mat4::from_translation(-Vec3::Y),
        ),
    ])
    .unwrap()
    .with_bone_names(["Root".to_string(), "Arm".to_string()])
    .unwrap()
}

/// A clip of two frames over a second that turns the arm a quarter turn about Z.
fn raise_arm() -> Animation {
    Animation {
        name: "Raise".into(),
        first_frame: 0,
        last_frame: 1,
        seconds_per_frame: 1.0,
        fps: 1.0,
        translations: vec![TranslationTrack {
            target: "Arm".into(),
            target_id: 2,
            inverse_bone_length: 1.0,
            keys: vec![
                Key {
                    frame: 0,
                    value: [0.0, 1.0, 0.0],
                },
                Key {
                    frame: 1,
                    value: [0.0, 1.0, 0.0],
                },
            ],
        }],
        rotations: vec![RotationTrack {
            target: "Arm".into(),
            target_id: 2,
            keys: vec![
                Key {
                    frame: 0,
                    value: [0.0, 0.0, 0.0, 1.0],
                },
                Key {
                    frame: 1,
                    value: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2).to_array(),
                },
            ],
        }],
        scalars: Vec::new(),
        events: Vec::new(),
    }
}

pub(crate) fn rig() -> BoneRig {
    let set = AnimSet {
        name: "Animations".into(),
        animations: vec![raise_arm()],
    };
    BoneRig::new(
        skeleton(),
        vec![Arc::new(set)],
        &[crate::hull::part_id("Arm")],
    )
    .expect("the arm carries a hull")
}

fn layer(seconds: f32, looping: bool) -> Layer<'static> {
    Layer {
        clip: "Raise",
        seconds,
        looping,
    }
}

#[test]
fn a_rig_needs_a_bone_with_a_hull() {
    assert!(BoneRig::new(skeleton(), Vec::new(), &[]).is_none());
    assert!(BoneRig::new(skeleton(), Vec::new(), &[crate::hull::part_id("Tail")]).is_none());
}

#[test]
fn the_arm_part_moves_with_its_clip_and_rests_at_its_start() {
    let rig = rig();
    let arm = crate::hull::part_id("Arm");
    // No clip, or the clip at its first frame: the bind pose, nothing moved.
    assert!(rig.parts(&[]).is_empty());
    assert!(rig.parts(&[layer(0.0, false)]).is_empty());
    // A second in, the arm has turned a quarter about its own pivot, a metre up.
    let parts = rig.parts(&[layer(1.0, false)]);
    let [moved] = parts[..] else {
        panic!("one part: {parts:?}");
    };
    assert_eq!(moved.part, arm);
    let tip = moved.moved.transform_point3(Vec3::new(0.0, 2.0, 0.0));
    assert!((tip - Vec3::new(-1.0, 1.0, 0.0)).length() < 1e-4, "{tip}");
}

#[test]
fn a_clip_held_or_looped_ends_where_the_play_says() {
    let rig = rig();
    // Held: long after its end the arm stays turned.
    assert_eq!(rig.parts(&[layer(5.0, false)]).len(), 1);
    // Looped: a whole pass later it is at the start again.
    assert!(rig.parts(&[layer(1.0 + 1e-9 + 4.0, true)]).is_empty());
    // Looped, half a pass in: half the turn.
    let half = rig.parts(&[layer(0.5, true)]);
    let tip = half[0].moved.transform_point3(Vec3::new(0.0, 2.0, 0.0));
    let turn = std::f32::consts::FRAC_PI_4;
    assert!((tip.x + turn.sin()).abs() < 1e-3, "{tip}");
}

#[test]
fn a_clip_laid_over_another_moves_only_the_bones_it_has_keys_for() {
    let rig = rig();
    // A name the model has no clip for changes nothing.
    let none = Layer {
        clip: "Nothing",
        seconds: 1.0,
        looping: false,
    };
    assert!(rig.parts(&[none]).is_empty());
    // The later layer wins on the bones both have.
    let back = rig.parts(&[layer(1.0, false), layer(0.0, false)]);
    assert!(back.is_empty(), "{back:?}");
    assert_eq!(rig.seconds_of("raise"), Some(2.0));
    assert_eq!(rig.seconds_of("rai"), Some(2.0));
}

#[test]
fn the_action_clock_restarts_on_a_new_clip_or_a_new_serial() {
    let mut clock = ActionClock::default();
    clock.advance(Some(("Swing", 1)), 0.1);
    assert_eq!(clock.seconds, 0.0);
    clock.advance(Some(("Swing", 1)), 0.1);
    clock.advance(Some(("Swing", 1)), 0.1);
    assert!((clock.seconds - 0.2).abs() < 1e-6);
    // The same clip started again.
    clock.advance(Some(("Swing", 2)), 0.1);
    assert_eq!(clock.seconds, 0.0);
    clock.advance(Some(("Swing", 2)), 0.25);
    // Another clip.
    clock.advance(Some(("Leap", 2)), 0.1);
    assert_eq!(clock.seconds, 0.0);
    // None.
    clock.advance(None, 0.1);
    assert_eq!(clock, ActionClock::default());
}
