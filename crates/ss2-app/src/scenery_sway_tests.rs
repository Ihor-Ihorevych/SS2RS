use super::*;
use crate::level_session::WorldUpload;
use crate::scenery_render;
use ss2_core::math::Quat;
use ss2_world::scene::test_skinned_bar;

/// The test bar as what a tree turns into: it shakes for half a second and sways for ever.
const CLIPS: PhaseClips = PhaseClips {
    model: 0,
    shake: Some(0),
    sway: Some(1),
};

/// The test bar with two clips: the first lasts half a second and the second four.
fn tree() -> SkinnedModelData {
    let mut bar = test_skinned_bar();
    let mut shake = bar.animations[0].clone();
    shake.duration = 0.5;
    let mut sway = shake.clone();
    sway.duration = 4.0;
    bar.animations = vec![shake, sway];
    bar
}

/// `trees` pillars in a row, a metre apart, each of which breaks into the test bar.
fn row(trees: usize) -> LevelScene {
    let mut room = LevelScene::test_room();
    room.skinned_models = vec![tree()];
    let pillar = room.instances[3].clone();
    for i in 0..trees {
        let mut one = pillar.clone();
        one.transform.translation = Vec3::new(i as f32, 0.0, 0.0);
        room.instances.push(one);
        room.breakables.push(Breakable {
            placement: PlacementRef::Static(room.instances.len() - 1),
            phases: vec![pillar.model],
            moving: vec![Some(CLIPS)],
        });
    }
    room
}

/// Which move, without a renderer: every animated build is taken to be on the GPU.
fn ready(scene: &LevelScene) -> Sway {
    let looks = (0..scene.skinned_models.len() as u32).map(|m| (m, Vec::new()));
    Sway {
        looks: looks.collect(),
        ..Sway::default()
    }
}

fn broke(scene: &LevelScene, breakable: usize) -> CombatFx {
    let (at, _, _) = scene
        .placement(scene.breakables[breakable].placement)
        .unwrap();
    let model = model_at(scene, &scene.breakables[breakable], 0).unwrap();
    // As the network rounds it, and in other letters.
    let near = at.translation + Vec3::splat(0.01);
    CombatFx::Broke(ModelBreak::new(
        model.to_uppercase(),
        near,
        Quat::IDENTITY,
        1.0,
    ))
}

#[test]
fn a_tree_shakes_once_as_it_breaks_and_sways_on() {
    let tree = tree();
    let at = |time| player_at(&tree, CLIPS, Some(10.0), time);
    assert_eq!(at(10.0), Some(AnimationPlayer::once(0, 10.0)));
    assert_eq!(at(10.4), Some(AnimationPlayer::once(0, 10.0)));
    // The swaying has run since the break: it does not start where the shake ends.
    assert_eq!(at(10.6), Some(AnimationPlayer::looping(1, 10.0)));
    assert_eq!(at(99.0), Some(AnimationPlayer::looping(1, 10.0)));
    // One that only shakes stands at rest again.
    let once = PhaseClips {
        sway: None,
        ..CLIPS
    };
    let at = |time| player_at(&tree, once, Some(10.0), time);
    assert_eq!(at(10.4), Some(AnimationPlayer::once(0, 10.0)));
    assert_eq!(at(10.6), None);
}

/// A loaded save and a guest who joins late are told of a phase without the moment it broke in.
#[test]
fn what_was_broken_before_sways_and_does_not_shake() {
    let room = row(2);
    let mut sway = ready(&room);
    assert!(sway.choose(&room, &[1, 0], true, Vec3::ZERO, 50.0));
    assert!(sway.moves(0) && !sway.moves(1));
    assert_eq!(sway.broke_at(0, 1), None);
    let player = player_at(&room.skinned_models[0], CLIPS, None, 50.0);
    assert_eq!(player, Some(AnimationPlayer::looping(1, 0.0)));
    // One that only shakes has nothing to show then.
    let once = PhaseClips {
        sway: None,
        ..CLIPS
    };
    let player = player_at(&room.skinned_models[0], once, None, 50.0);
    assert_eq!(player, None);
}

#[test]
fn a_break_is_known_by_its_model_and_its_place() {
    let mut room = row(3);
    let mut sway = ready(&room);
    sway.hear(&room, &[broke(&room, 1)], 7.0);
    assert_eq!(sway.broke_at(1, 1), Some(7.0));
    assert_eq!(sway.broke_at(0, 1), None);
    // Another thing in the same place is not it.
    let mut other = broke(&room, 2);
    if let CombatFx::Broke(b) = &mut other {
        b.model = "Content/Other.mdl".into();
    }
    sway.hear(&room, &[other], 8.0);
    assert_eq!(sway.broke_at(2, 1), None);
    // The next phase is a break of its own: the first one's shake is over with it.
    room.models.push(room.models[0].clone());
    room.models.last_mut().unwrap().name = "stump".into();
    let stump = room.models.len() as u32 - 1;
    room.breakables[1].phases = vec![stump, room.instances[0].model];
    if let CombatFx::Broke(mut b) = broke(&room, 1) {
        b.model = "Stump".into();
        sway.hear(&room, &[CombatFx::Broke(b)], 9.0);
    }
    assert_eq!(sway.broke_at(1, 1), None);
    assert_eq!(sway.broke_at(1, 2), Some(9.0));
}

/// With a forest broken, the pool of animated meshes does not grow without end.
#[test]
fn only_the_nearest_move_and_the_rest_stand_still() {
    let trees = MOVING_MAX + 20;
    let room = row(trees);
    let mut sway = ready(&room);
    let phases = vec![1; trees];
    assert!(sway.choose(&room, &phases, true, Vec3::ZERO, 0.0));
    let who = |sway: &Sway| -> Vec<usize> { (0..trees).filter(|&i| sway.moves(i)).collect() };
    assert_eq!(who(&sway), (0..MOVING_MAX).collect::<Vec<_>>());
    // A few steps change nothing, and nothing has to be sent.
    sway.stale = false;
    assert!(!sway.choose(&room, &phases, false, Vec3::X * 5.0, 0.1));
    assert!(!sway.is_stale());
    // At the other end of the row it is the others.
    let end = Vec3::X * trees as f32;
    assert!(sway.choose(&room, &phases, false, end, 0.2));
    assert!(sway.is_stale());
    assert_eq!(who(&sway), (20..trees).collect::<Vec<_>>());
    // Fewer than the limit all move, and walking does not have them looked for again.
    let few = row(3);
    let mut sway = ready(&few);
    assert!(sway.choose(&few, &[1; 3], true, Vec3::ZERO, 0.0));
    assert!(!sway.choose(&few, &[1; 3], false, Vec3::X * 500.0, 0.1));
}

/// What stands still again after its shake leaves the pool once somebody looks.
#[test]
fn one_that_only_shakes_leaves_the_pool_afterwards() {
    let mut room = row(2);
    let once = PhaseClips {
        sway: None,
        ..CLIPS
    };
    for b in &mut room.breakables {
        b.moving = vec![Some(once)];
    }
    let mut sway = ready(&room);
    sway.hear(&room, &[broke(&room, 0)], 1.0);
    assert!(sway.choose(&room, &[1, 0], true, Vec3::ZERO, 1.0));
    assert!(sway.moves(0));
    // A second tree breaks later: the first is over by then.
    sway.hear(&room, &[broke(&room, 1)], 5.0);
    assert!(sway.choose(&room, &[1, 1], true, Vec3::ZERO, 5.0));
    assert!(!sway.moves(0) && sway.moves(1));
}

/// The picture: a pillar that broke is drawn as its animated build, and not as the still one too.
#[test]
fn the_animated_build_is_drawn_in_place_of_the_still_one() {
    let _gpu = crate::test_frames::gpu_guard();
    let Ok(mut renderer) = Renderer::new_offscreen((160, 90)) else {
        return;
    };
    let mut room = LevelScene::test_room();
    room.skinned_models = vec![tree()];
    room.breakables = vec![Breakable {
        placement: PlacementRef::Static(3),
        phases: vec![room.instances[3].model],
        moving: vec![Some(CLIPS)],
    }];
    let mut upload: WorldUpload = crate::level_session::upload(&mut renderer, &room).unwrap();
    assert!(!upload.scenery.sway.looks.is_empty(), "it is on the GPU");
    let camera = crate::level_session::start_camera(&room);
    let known = upload.base_skinned.len();
    let mut frame = |upload: &mut WorldUpload, time: f32| {
        upload.scenery.sway.hear(&room, &[], time);
        let eye = camera.position;
        scenery_render::show_phases(&mut renderer, &room, upload, Some(vec![1]), eye, time)
            .unwrap();
        if upload.scenery.sway.is_stale() {
            let mut draws = PoolDraws::after(known);
            upload.scenery.sway.add(&room, &mut draws);
            assert_eq!(draws.added().len(), room.skinned_models[0].parts.len());
            draws.send(&mut renderer).unwrap();
        }
        upload
            .scenery
            .sway
            .pose(&mut renderer, &room, time)
            .unwrap();
        let items = std::sync::Arc::default();
        crate::level_session::pose_attachments(&mut renderer, &room, upload, &items, vec![], 0.0)
            .unwrap();
        let sky = crate::level_session::SKY;
        let picture = renderer.render_world_to_image(&camera, None, sky);
        picture.unwrap().pixels
    };
    upload.scenery.sway.hear(&room, &[broke(&room, 0)], 1.0);
    let first = frame(&mut upload, 1.0);
    assert!(upload.scenery.sway.moves(0));
    let later = frame(&mut upload, 1.2);
    assert!(first != later, "it shakes");
    // The still one is not there as well: without the animated draws nothing of it is left.
    let still = upload.scenery.still();
    assert_eq!(still, [scenery_render::NOT_STILL]);
}
