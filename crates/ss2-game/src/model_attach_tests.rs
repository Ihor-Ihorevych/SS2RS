//! Unit tests for [`super`]: a slot on a bone follows the bone through an animation.

use super::*;
use ss2_format_ans::{Animation, Key, RotationTrack, TranslationTrack};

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

fn slot_at(z: f32) -> Placement {
    Placement::new(Vec3::new(0.0, 0.0, z), Quat::IDENTITY)
}

/// An animation that turns the arm a quarter turn about Z over two frames.
fn raise_arm() -> Animation {
    Animation {
        name: "Raise".into(),
        first_frame: 0,
        last_frame: 1,
        seconds_per_frame: 0.5,
        fps: 2.0,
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

#[test]
fn a_slot_on_a_bone_is_where_the_bone_is_at_rest() {
    let rig = AttachmentRig::from_parts(skeleton(), [("Barrel01".to_string(), 2, slot_at(-0.5))]);
    let p = rig.place_at_rest("Barrel01").unwrap();
    assert!(
        (p.position - Vec3::new(0.0, 1.0, -0.5)).length() < 1e-5,
        "{p:?}"
    );
    assert!(rig.has("barrel01"), "names compare ignoring case");
    assert!(!rig.has("Barrel02"));
}

#[test]
fn a_slot_follows_its_bone_through_an_animation() {
    let rig = AttachmentRig::from_parts(skeleton(), [("Barrel01".to_string(), 2, slot_at(-2.0))]);
    let anim = raise_arm();
    // Frame 0: the pose is the rest pose.
    let start = rig.place_at("Barrel01", &anim, 0.0).unwrap();
    assert!(
        (start.position - Vec3::new(0.0, 1.0, -2.0)).length() < 1e-4,
        "{start:?}"
    );
    // Frame 1: the arm has turned a quarter about Z; the slot 2 m along its -Z stays on the Z
    // axis (a turn about Z does not move it) and the arm's own bone stays a metre up.
    let end = rig.place_at("Barrel01", &anim, 1.0).unwrap();
    assert!(
        (end.position - Vec3::new(0.0, 1.0, -2.0)).length() < 1e-4,
        "{end:?}"
    );
    // The slot's forward turned with the bone: -Z stays -Z for a turn about Z, so use a slot
    // offset sideways to see the turn.
    let rig = AttachmentRig::from_parts(
        skeleton(),
        [(
            "Hand".to_string(),
            2,
            Placement::new(Vec3::X, Quat::IDENTITY),
        )],
    );
    let start = rig.place_at("Hand", &anim, 0.0).unwrap();
    assert!((start.position - Vec3::new(1.0, 1.0, 0.0)).length() < 1e-4);
    let end = rig.place_at("Hand", &anim, 1.0).unwrap();
    assert!(
        (end.position - Vec3::new(0.0, 2.0, 0.0)).length() < 1e-4,
        "a quarter turn about Z lifts a point on +X to +Y: {end:?}"
    );
    let halfway = rig.place_at("Hand", &anim, 0.5).unwrap();
    assert!(
        halfway.position.y > 1.3 && halfway.position.y < 1.8,
        "{halfway:?}"
    );
}

#[test]
fn a_bone_name_is_an_attachment_too_and_an_unknown_name_is_none() {
    let rig = AttachmentRig::from_parts(skeleton(), []);
    let p = rig.place_at_rest("arm").unwrap();
    assert!((p.position - Vec3::Y).length() < 1e-5);
    assert!(rig.place_at_rest("nothing").is_none());
    assert_eq!(rig.names(), vec!["Root".to_string(), "Arm".to_string()]);
}

#[test]
fn origin_slots_stay_put_and_a_placement_goes_through_a_transform() {
    let rig = AttachmentRig::with_origin_slots([("Mouth".to_string(), slot_at(-1.0))]);
    let p = rig.place_at("Mouth", &raise_arm(), 1.0).unwrap();
    assert!((p.position - Vec3::new(0.0, 0.0, -1.0)).length() < 1e-5);
    // A puppet turned half way round and standing at (10, 0, 0): -1 along its model's -Z lands
    // at +1 along world Z, and the slot faces +Z.
    let world = Mat4::from_rotation_translation(
        Quat::from_rotation_y(std::f32::consts::PI),
        Vec3::X * 10.0,
    );
    let w = p.transformed(&world);
    assert!(
        (w.position - Vec3::new(10.0, 0.0, 1.0)).length() < 1e-4,
        "{w:?}"
    );
    assert!((w.forward() - Vec3::Z).length() < 1e-4, "{:?}", w.forward());
}

#[test]
fn a_model_s_slot_sits_on_the_bone_it_names_or_does_not_exist() {
    let child = |parent_bone: u32, parent_name: &str| AttachmentChild {
        name: "Barrel01".into(),
        parent_bone,
        parent_name: parent_name.into(),
        rotation: Quat::IDENTITY,
        translation: Vec3::new(0.0, 0.0, -1.0),
        scale: Vec3::ONE,
        model: AttachedModel::None,
        hidden: true,
    };
    let skeleton = skeleton();
    // The number 1 is the root's id here: the name decides.
    assert_eq!(slot_bone(&child(1, "Arm"), Some(&skeleton)), Some(Some(1)));
    // No bone named: the model's origin, with a skeleton or without.
    assert_eq!(slot_bone(&child(0, ""), Some(&skeleton)), Some(None));
    assert_eq!(slot_bone(&child(0, ""), None), Some(None));
    // A bone that is not there: no slot.
    assert_eq!(slot_bone(&child(2, "Tail"), Some(&skeleton)), None);
    assert_eq!(slot_bone(&child(2, "Arm"), None), None);
}

#[test]
fn a_slot_in_motion_follows_its_bone_and_loops() {
    let local = Mat4::from_translation(Vec3::X);
    // The arm's bone, a metre up, turns a quarter about Z in half a second (T09-273).
    let motion = SlotMotion::new(skeleton(), 1, local, raise_arm());
    let at = |t: f64| motion.at(t).transform_point3(Vec3::ZERO);
    assert!((at(0.0) - Vec3::new(1.0, 1.0, 0.0)).length() < 1e-4);
    let turned = at(0.25);
    assert!(turned.y > 1.3 && turned.y < 1.8, "{turned:?}");
    let period = 0.5;
    assert!(
        (at(0.25 + 4.0 * period) - turned).length() < 1e-4,
        "it repeats"
    );
}

/// How many clips of `path`'s model there are, and how many take its `Barrel01` over a centimetre or a degree from
/// where it is at rest.
fn clips_moving_the_barrel(vfs: &dyn Vfs, path: &str) -> (usize, usize) {
    let bytes = vfs
        .read(&VfsPath::new(path).unwrap())
        .unwrap_or_else(|e| panic!("{path}: {e}"));
    let model = Model::from_bytes(&bytes).unwrap_or_else(|e| panic!("{path}: {e}"));
    let rig = AttachmentRig::from_model(vfs, &model);
    let rest = rig.place_at_rest("Barrel01").expect("a barrel slot");
    let sets = model.anim_sets.iter().filter_map(|source| match source {
        AnimSetSource::Embedded(set) => Some(set.clone()),
        AnimSetSource::External(path) => {
            let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
            AnimSet::from_bytes(&bytes).ok()
        }
        _ => None,
    });
    let (mut clips, mut moving) = (0, 0);
    for set in sets {
        for clip in &set.animations {
            clips += 1;
            moving += usize::from((clip.first_frame..=clip.last_frame).any(|frame| {
                let at = rig
                    .place_at("Barrel01", clip, frame as f32)
                    .expect("the slot is there in every pose");
                at.position.distance(rest.position) > 0.01
                    || at.forward().dot(rest.forward()) < 1.0_f32.to_radians().cos()
            }));
        }
    }
    (clips, moving)
}

/// T09-122: no gun or staff a foe's model holds has a clip at all, so its rest pose places its barrel.
#[test]
fn no_clip_of_a_foes_held_gun_moves_its_barrel() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let models = "content/serioussam2/models";
    // The control: the player's minigun, whose barrel its clips do move.
    let (_, moving) =
        clips_moving_the_barrel(&vfs, &format!("{models}/weapons/minigun/minigun_fp.mdl"));
    assert!(moving > 0, "the measure sees a moving barrel");
    for gun in [
        "enemies/flyingkleer/shotgun",
        "enemies/zombieagent/shotgun",
        "enemies/zombiesoldier/minigun",
        "enemies/scifisoldier/commander_gun",
        "enemies/scifisoldier/debris/commander_gun",
        "enemies/scifisoldier/debris/destroyercannon",
        "enemies/scifisoldier/debris/gruntrifle",
        "enemies/scifisoldier/debris/gunnerbazooka",
        "npcs/brimland/shaman_staff",
        "npcs/simbas/chief_staff",
    ] {
        let (clips, moving) = clips_moving_the_barrel(&vfs, &format!("{models}/{gun}.mdl"));
        assert_eq!((clips, moving), (0, 0), "{gun} has no clips at all");
    }
}
