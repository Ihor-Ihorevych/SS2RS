//! Tests of `crate::script_anim` (T09-106): clip time to pose selection and the fade rules.

use super::*;
use ss2_core::math::Quat;
use ss2_game::entities::GameplayWorld;
use ss2_world::scene::{AnimKey, BoneTrack};

const QUARTER_TURN: f32 = std::f32::consts::FRAC_PI_2;

/// The test bar with a second animation, `Turn`: bone 1 turns a quarter about Z over one second
/// (last key at 1 s) and the clip lasts 1.5 s (one frame more than its last key, as the loader
/// binds a clip). Index 0 is the bar's own `Bend`.
fn bar() -> SkinnedModelData {
    let mut model = ss2_world::scene::test_skinned_bar();
    model.animations.push(SkeletalAnimation {
        name: "Turn".into(),
        duration: 1.5,
        tracks: vec![BoneTrack {
            bone: 1,
            translations: Vec::new(),
            rotations: vec![
                AnimKey {
                    time: 0.0,
                    value: Quat::IDENTITY.to_array(),
                },
                AnimKey {
                    time: 1.0,
                    value: Quat::from_rotation_z(QUARTER_TURN).to_array(),
                },
            ],
        }],
    });
    model
}

/// The angle bone 1 is turned by in `palette`, about Z (the bar's bones stack along Y).
fn tip_angle(palette: &[Mat4]) -> f32 {
    let (_, rotation, _) = palette[1].to_scale_rotation_translation();
    2.0 * rotation.z.atan2(rotation.w)
}

fn listed(clip: &str, mode: MacroAnimMode, started_tick: u64, offset: f32) -> MacroAnimation {
    MacroAnimation {
        clip: clip.into(),
        mode,
        loops: None,
        offset,
        seconds: Some(1.5),
        started_tick,
        speed: 1.0,
    }
}

/// The base: the bar's `Bend` held at its first frame (a placement that plays an action holds).
fn base() -> AnimationPlayer {
    AnimationPlayer::held(0)
}

/// A queue after the script started `mode` on `Turn` at app time `now` (macro tick 0, world clock 0).
fn started(model: &SkinnedModelData, mode: MacroAnimMode, now: f32) -> ScriptQueue {
    let mut q = ScriptQueue::default();
    q.sync(model, &[listed("Turn", mode, 0, 0.0)], 0.0, now, 0.2);
    q
}

#[test]
fn a_clip_is_full_weight_until_its_last_frame_then_only_a_play_once_fades() {
    for end in [ClipEnd::Loop, ClipEnd::Stay] {
        assert_eq!(clip_weight(end, 99.0, 1.0, 0.2), 1.0);
    }
    assert_eq!(clip_weight(ClipEnd::FadeOut, 1.0, 1.0, 0.2), 1.0);
    assert!((clip_weight(ClipEnd::FadeOut, 1.1, 1.0, 0.2) - 0.5).abs() < 1e-5);
    assert_eq!(clip_weight(ClipEnd::FadeOut, 1.2, 1.0, 0.2), 0.0);
    assert_eq!(clip_weight(ClipEnd::FadeOut, 5.0, 1.0, 0.2), 0.0);
    // No fade time: gone as soon as it is over.
    assert_eq!(clip_weight(ClipEnd::FadeOut, 1.01, 1.0, 0.0), 0.0);
    assert_eq!(state_factor(0.1, 0.2), 0.5);
    assert_eq!(state_factor(3.0, 0.2), 1.0);
    assert_eq!(state_factor(0.0, 0.0), 1.0);
}

#[test]
fn a_script_mode_maps_to_what_the_clip_does_at_its_end() {
    assert_eq!(ClipEnd::from(MacroAnimMode::Once), ClipEnd::FadeOut);
    assert_eq!(ClipEnd::from(MacroAnimMode::Stay), ClipEnd::Stay);
    assert_eq!(ClipEnd::from(MacroAnimMode::Loop), ClipEnd::Loop);
}

#[test]
fn without_a_clip_the_base_shows() {
    let model = bar();
    let mut q = ScriptQueue::default();
    q.sync(&model, &[], 0.0, 0.0, 0.2);
    assert!(!q.is_live());
    assert!(q.palette(&model, &base(), 1.0).is_none());
}

#[test]
fn a_clip_fades_in_over_the_fade_time_then_follows_its_own_time() {
    let model = bar();
    let mut q = started(&model, MacroAnimMode::Stay, 0.0);
    // Just started: still the base (the bar's first frame: not turned).
    let p0 = q.palette(&model, &base(), 0.0).unwrap();
    assert!(tip_angle(&p0).abs() < 1e-4);
    // A tenth of a second later the clip is 0.1 s in (0.1 of the quarter turn) and the state is
    // halfway faded in.
    let p = q.palette(&model, &base(), 0.1).unwrap();
    let clip_at = QUARTER_TURN * 0.1;
    assert!(
        (tip_angle(&p) - clip_at * 0.5).abs() < 1e-3,
        "{}",
        tip_angle(&p)
    );
    // Faded in: exactly the clip's own pose at its time.
    let p = q.palette(&model, &base(), 0.5).unwrap();
    assert!((tip_angle(&p) - QUARTER_TURN * 0.5).abs() < 1e-3);
}

#[test]
fn a_stay_clip_holds_its_last_frame_a_loop_wraps_and_a_start_offset_skips_ahead() {
    let model = bar();
    let mut stay = started(&model, MacroAnimMode::Stay, 0.0);
    for now in [1.2, 7.0] {
        let p = stay.palette(&model, &base(), now).unwrap();
        assert!((tip_angle(&p) - QUARTER_TURN).abs() < 1e-3, "{now}");
    }
    // The clip lasts 1.5 s: at 1.6 s a loop is 0.1 s into its second pass.
    let mut looped = started(&model, MacroAnimMode::Loop, 0.0);
    let p = looped.palette(&model, &base(), 1.6).unwrap();
    assert!(
        (tip_angle(&p) - QUARTER_TURN * 0.1).abs() < 1e-3,
        "{}",
        tip_angle(&p)
    );
    // `PlayAnimWait(id, fade, 0.5)`: half a second in when it starts.
    let mut q = ScriptQueue::default();
    q.sync(
        &model,
        &[listed("Turn", MacroAnimMode::Stay, 0, 0.5)],
        0.0,
        0.0,
        0.2,
    );
    let p = q.palette(&model, &base(), 0.3).unwrap();
    assert!(
        (tip_angle(&p) - QUARTER_TURN * 0.8).abs() < 1e-3,
        "{}",
        tip_angle(&p)
    );
}

#[test]
fn a_play_once_clip_fades_out_after_its_last_frame_and_then_the_base_shows_again() {
    let model = bar();
    let mut q = started(&model, MacroAnimMode::Once, 0.0);
    // Last frame at 1 s: full pose; 0.1 s later (fade 0.2) half way back to the base.
    let at_end = q.palette(&model, &base(), 1.0).unwrap();
    assert!((tip_angle(&at_end) - QUARTER_TURN).abs() < 1e-3);
    let fading = q.palette(&model, &base(), 1.1).unwrap();
    assert!(
        (tip_angle(&fading) - QUARTER_TURN * 0.5).abs() < 1e-3,
        "{}",
        tip_angle(&fading)
    );
    // Over: nothing left to apply, the caller poses the base, and the queue is idle.
    assert!(q.palette(&model, &base(), 1.3).is_none());
    assert!(!q.is_live());
}

#[test]
fn stopping_a_clip_fades_it_out_over_the_fade_time() {
    let model = bar();
    let mut q = started(&model, MacroAnimMode::Stay, 0.0);
    let held = q.palette(&model, &base(), 2.0).unwrap();
    assert!((tip_angle(&held) - QUARTER_TURN).abs() < 1e-3);
    // The script stops it at 2 s: the list empties, a new state fades in the base alone.
    q.sync(&model, &[], 2.0, 2.0, 0.2);
    let p = q.palette(&model, &base(), 2.1).unwrap();
    assert!(
        (tip_angle(&p) - QUARTER_TURN * 0.5).abs() < 1e-3,
        "{}",
        tip_angle(&p)
    );
    // Faded out: the base alone, so nothing to apply, and the queue drops its old states.
    assert!(q.palette(&model, &base(), 2.3).is_none());
    assert!(!q.is_live());
}

#[test]
fn a_clip_the_model_does_not_have_changes_nothing() {
    let model = bar();
    let mut q = ScriptQueue::default();
    q.sync(
        &model,
        &[listed("NoSuchClip", MacroAnimMode::Stay, 0, 0.0)],
        0.0,
        0.0,
        0.2,
    );
    assert!(q.palette(&model, &base(), 1.0).is_none());
}

#[test]
fn a_clip_first_seen_late_is_placed_where_its_start_tick_says() {
    let model = bar();
    // Started at macro tick 60 (1 s); the world is at 1.5 s when the app first looks, app clock 10.
    let mut q = ScriptQueue::default();
    q.sync(
        &model,
        &[listed("Turn", MacroAnimMode::Stay, 60, 0.0)],
        1.5,
        10.0,
        0.2,
    );
    let p = q.palette(&model, &base(), 10.0).unwrap();
    // 0.5 s into the clip, and the state started with the clip (0.5 s ago): fully faded in.
    assert!(
        (tip_angle(&p) - QUARTER_TURN * 0.5).abs() < 1e-3,
        "{}",
        tip_angle(&p)
    );
}

#[test]
fn an_unchanged_list_does_not_start_a_new_state() {
    let model = bar();
    let list = [listed("Turn", MacroAnimMode::Stay, 0, 0.0)];
    let mut q = ScriptQueue::default();
    q.sync(&model, &list, 0.0, 0.0, 0.2);
    let states = q.states.len();
    q.sync(&model, &list, 0.5, 0.5, 0.2);
    assert_eq!(q.states.len(), states);
    // The same clip started again (a new tick) is a change.
    q.sync(
        &model,
        &[listed("Turn", MacroAnimMode::Stay, 30, 0.0)],
        0.5,
        0.5,
        0.2,
    );
    assert_eq!(q.states.len(), states + 1);
}

// ---- offscreen frames of real levels (data and GPU gated) ---------------------------------------

use crate::test_frames::{differing_pixels, shot_view};

/// A shot of `level` after its scripts ran for `script` seconds, from `eye` looking at `look`.
/// `None` when there is no GPU adapter.
fn shot(
    level: &str,
    name: &str,
    script: f32,
    no_clips: bool,
    eye: [f32; 3],
    look: [f32; 3],
) -> Option<Vec<u8>> {
    shot_view(
        level,
        name,
        (480, 270),
        crate::cli::LevelView {
            at: 0.0,
            script,
            no_clips,
            no_particles: false,
            eye: Some(eye),
            look: Some(look),
            shoot: None,
            hud: None,
        },
    )
}

/// `dm_branchester`'s rotating hut (a static model whose script starts the 8 s loop `Rotating` at
/// the start): the frames at 2 s and 4 s differ from each other and from the one without clips.
#[test]
fn a_static_model_a_script_animates_is_drawn_through_its_clip() {
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let (eye, look) = ([30.0, 24.5, 260.3], [30.0, 21.5, 251.3]);
    let level = "dm_branchester";
    let Some(plain) = shot(level, "branchester_noclips_2s", 2.0, true, eye, look) else {
        return;
    };
    let two = shot(level, "branchester_clips_2s", 2.0, false, eye, look).unwrap();
    let four = shot(level, "branchester_clips_4s", 4.0, false, eye, look).unwrap();
    let (a, b) = (
        differing_pixels(&plain, &two),
        differing_pixels(&two, &four),
    );
    eprintln!("branchester: clips vs none at 2 s differ in {a} pixels, 2 s vs 4 s in {b}");
    assert!(a > 300, "the clip is not drawn: {a} pixels differ");
    assert!(
        b > 300,
        "the clip does not move between 2 s and 4 s: {b} pixels differ"
    );
}

/// `1_4_approachingcity`'s drop ship (a character whose script plays `Doors_Opening` at the start):
/// a few ticks in, the shot with the clip differs from the one without.
#[test]
fn a_character_a_script_animates_is_drawn_through_its_clip() {
    let _gpu = crate::test_frames::gpu_guard();
    let _dir = ss2_testkit::require_game_data!();
    let (eye, look) = ([-187.4, 54.0, 536.0], [-187.4, 52.5, 526.8]);
    let level = "1_4_approachingcity";
    let Some(plain) = shot(level, "dropship_noclips_0p05s", 0.05, true, eye, look) else {
        return;
    };
    let with = shot(level, "dropship_clips_0p05s", 0.05, false, eye, look).unwrap();
    let n = differing_pixels(&plain, &with);
    eprintln!("drop ship: clip vs none differ in {n} pixels");
    assert!(n > 300, "the clip is not drawn: {n} pixels differ");
}

/// Every static model a script animates in the first seconds of `2_5_land_of_giants` (one is carried
/// by a mover) and `3_1_chifang_suburbs` finds its animated placement, and posing them with the
/// clips gives each a palette the renderer takes.
#[test]
fn script_animated_placements_are_found_and_posed_including_the_movers() {
    let _gpu = crate::test_frames::gpu_guard();
    use ss2_render::{RenderError, Renderer};
    let dir = ss2_testkit::require_game_data!();
    let game = crate::level_session::GameData::open(&dir).unwrap();
    let mut renderer = match Renderer::new_offscreen((64, 36)) {
        Ok(r) => r,
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    for level in ["2_5_land_of_giants", "3_1_chifang_suburbs"] {
        let info = game.find(level).unwrap();
        let scene = game.load(info, &mut |_| {}).unwrap();
        let bytes = game.vfs().read(&info.wld).unwrap();
        let mut world = GameplayWorld::new();
        world.spawn_level(&bytes).unwrap();
        world.resolve_macro_files(game.vfs());
        world.register_mover_parts(&scene);
        let uploaded = crate::level_session::upload(&mut renderer, &scene).unwrap();
        let far = ss2_core::math::Vec3::splat(1.0e6);
        world.sync_player(0, far, true, 100.0);
        for _ in 0..180 {
            world.think_triggers(1.0 / 60.0, far);
        }
        let animated: Vec<_> = world.script_animated().collect();
        assert!(!animated.is_empty(), "{level}: no script clip started");
        let mut draw = ScriptDraw::default();
        let posed = draw
            .pose_static(
                &mut renderer,
                &scene,
                &world,
                &uploaded.movers,
                2.0,
                &mut crate::level_session::PoseMemo::default(),
            )
            .unwrap();
        let placed = animated
            .iter()
            .filter(|&&id| draw.placement(id).is_some())
            .count();
        eprintln!(
            "{level}: {} script-animated, {placed} with an animated placement, {posed} posed",
            animated.len()
        );
        assert_eq!(
            placed,
            animated.len(),
            "{level}: a script-animated model has no placement"
        );
        assert_eq!(posed, placed, "{level}");
    }
}

/// Frame cost: one script pose of a real model (the biggest skeleton of three levels, up to 3 clips) in microseconds.
#[test]
fn posing_a_script_clip_is_cheap() {
    let dir = ss2_testkit::require_game_data!();
    let game = crate::level_session::GameData::open(&dir).unwrap();
    // The model with the most bones of three levels, with a clip or two to lay over its own.
    let scenes: Vec<_> = ["dm_branchester", "3_1_chifang_suburbs", "7_1_city_part_i"]
        .iter()
        .map(|l| game.load(game.find(l).unwrap(), &mut |_| {}).unwrap())
        .collect();
    let model = scenes
        .iter()
        .flat_map(|s| s.skinned_models.iter())
        .max_by_key(|m| m.skeleton.bones().len())
        .expect("an animated model");
    let inst = AnimationPlayer::held(model.default_animation);
    let list: Vec<MacroAnimation> = model
        .animations
        .iter()
        .take(3)
        .map(|a| listed(&a.name, MacroAnimMode::Loop, 0, 0.0))
        .collect();
    let mut q = ScriptQueue::default();
    q.sync(model, &list, 0.0, 0.0, 0.2);
    let started = std::time::Instant::now();
    let runs = 2000;
    let mut bones = 0;
    for i in 0..runs {
        bones = q
            .palette(model, &inst, 1.0 + i as f32 * 0.016)
            .unwrap()
            .len();
    }
    let each = started.elapsed().as_secs_f64() * 1.0e6 / f64::from(runs);
    eprintln!(
        "script pose of {} clips on {bones} bones: {each:.1} us each (unoptimised build)",
        list.len()
    );
    assert!(each < 2000.0, "{each} us per pose");
}

/// T09-276: an action goes over what is under it, bone by bone, and backwards from its end.
#[test]
fn an_action_moves_only_the_bones_it_has_keys_for() {
    let model = bar();
    let action = |speed| Layers {
        life: None,
        player: base(),
        body: None,
        action: Some(Action {
            player: AnimationPlayer::once(1, 0.0),
            speed,
        }),
    };
    let under = Layers::from(&base()).pose(&model, 1.0);
    let over = action(1.0).pose(&model, 1.0);
    assert_eq!(over[0], under[0], "a bone without keys stays");
    assert_ne!(over[1], under[1]);
    let palette = |layers: Layers, time| {
        let pose = layers.pose(&model, time);
        model.skeleton.model_transforms(&pose).unwrap()
    };
    assert!((tip_angle(&palette(action(2.0), 0.25)) - QUARTER_TURN / 2.0).abs() < 1e-3);
    assert!((tip_angle(&palette(action(-1.0), 0.0)) - QUARTER_TURN).abs() < 1e-3);
    assert!(tip_angle(&palette(action(-1.0), 1.5)).abs() < 1e-3);
}

/// T09-900: the clip of being alive moves what no other clip moves, and nothing else.
#[test]
fn the_clip_of_being_alive_lies_under_the_others() {
    let mut model = bar();
    let spinning = Layers {
        life: Some(AnimationPlayer::looping(1, 0.0)),
        ..Layers::from(&base())
    };
    // The clip on top has keys for the bone: it wins.
    let on_top = Layers::from(&base()).pose(&model, 0.5);
    assert_eq!(spinning.pose(&model, 0.5), on_top);
    // It has none: the bone turns, and the others are as the clip on top has them.
    model.animations[0].tracks.retain(|t| t.bone != 1);
    let still = Layers::from(&base()).pose(&model, 0.5);
    let turned = spinning.pose(&model, 0.5);
    assert_eq!(turned[0], still[0]);
    let angle = turned[1].rotation.angle_between(still[1].rotation);
    assert!((angle - QUARTER_TURN / 2.0).abs() < 1e-3, "{angle}");
}

#[test]
fn a_change_in_the_middle_of_a_fade_goes_on_from_what_is_seen() {
    let model = bar();
    let straight = Layers::from(&base());
    let turned = Layers::from(&AnimationPlayer::once(1, -10.0));
    let angle = |fades: &Fades, now: Layers, time: f32| {
        let faded = Faded {
            fades,
            now,
            seconds: 0.2,
        };
        let pose = faded.base_pose(&model, time);
        tip_angle(&model.skeleton.model_transforms(&pose).unwrap())
    };
    let mut fades = Fades::default();
    fades.replace(straight, 0.0);
    let half = angle(&fades, turned, 0.1);
    assert!((half - QUARTER_TURN / 2.0).abs() < 1e-3, "{half}");
    // Halfway in, it goes back: nothing jumps.
    fades.replace(turned, 0.1);
    assert!((angle(&fades, straight, 0.1) - half).abs() < 1e-3);
    assert!(angle(&fades, straight, 0.3).abs() < 1e-3);
    // The first fade is over before the second.
    assert!(fades.settle(0.25, 0.2));
    assert_eq!(fades.0.len(), 1);
    assert!(!fades.settle(0.35, 0.2));
}

/// The bits of a palette, to compare two palettes for being the same and not only close.
fn bits(palette: &[Mat4]) -> Vec<u32> {
    palette
        .iter()
        .flat_map(|m| m.to_cols_array().map(f32::to_bits))
        .collect()
}

/// Queues of every kind the script can make of a static model: each end mode started at several moments, one that was
/// stopped (the clip fades out under a state with none), one given a second clip over the first, one with an offset
/// and one with a speed.
fn queues(model: &SkinnedModelData) -> Vec<ScriptQueue> {
    let mut all = Vec::new();
    for mode in [
        MacroAnimMode::Once,
        MacroAnimMode::Stay,
        MacroAnimMode::Loop,
    ] {
        for at in [0.0, 0.3, 1.5, 3.0, 10.0] {
            all.push(started(model, mode, at));
        }
    }
    let mut stopped = started(model, MacroAnimMode::Loop, 0.0);
    stopped.sync(model, &[], 0.0, 0.7, 0.2);
    all.push(stopped);
    let mut over = started(model, MacroAnimMode::Stay, 0.0);
    over.sync(
        model,
        &[
            listed("Turn", MacroAnimMode::Stay, 0, 0.0),
            listed("Bend", MacroAnimMode::Loop, 1, 0.25),
        ],
        0.0,
        1.0,
        0.2,
    );
    all.push(over);
    let mut offset = ScriptQueue::default();
    offset.sync(
        model,
        &[listed("Turn", MacroAnimMode::Once, 0, 0.5)],
        0.0,
        0.0,
        0.2,
    );
    all.push(offset);
    let mut fast = ScriptQueue::default();
    let mut clip = listed("Turn", MacroAnimMode::Loop, 0, 0.0);
    clip.speed = 2.5;
    fast.sync(model, &[clip], 0.0, 0.0, 0.2);
    all.push(fast);
    all
}

/// T09-770: the palette a shared cache gives is the one the queue makes by itself, bit for bit, for every queue and
/// every moment, with the cache shared by all of them and kept from frame to frame.
#[test]
fn a_shared_palette_is_the_one_the_queue_makes() {
    let model = bar();
    let bases = [
        AnimationPlayer::held(0),
        AnimationPlayer::looping(0, 0.0),
        AnimationPlayer::looping(1, 0.4),
        AnimationPlayer::once(1, -10.0),
        // An animation the model does not have: the rest pose.
        AnimationPlayer::held(9),
    ];
    let mut cache = PaletteCache::default();
    let mut live: Vec<_> = queues(&model)
        .into_iter()
        .flat_map(|q| bases.iter().map(move |b| (q.clone(), *b)))
        .collect();
    let mut shown = 0;
    for step in 0..400 {
        let now = step as f32 * 0.037;
        cache.next_frame();
        for (queue, base) in live.iter_mut().map(|(q, b)| (q, &*b)) {
            let mut alone = queue.clone();
            let want = alone.palette(&model, base, now);
            let got = cache.palette(queue, 3, &model, base, now);
            match (want, got) {
                (None, None) => {}
                (Some(want), Some(got)) => {
                    assert_eq!(bits(&want), bits(&got), "at {now} s");
                    shown += 1;
                }
                (want, got) => panic!("at {now} s: {want:?} against {got:?}"),
            }
            // Both left the queue the same, so the next frame goes on from the same stack.
            assert_eq!(queue.states, alone.states, "at {now} s");
            assert_eq!(queue.is_live(), alone.is_live());
        }
    }
    assert!(shown > 1000, "{shown}");
}

/// T09-770: placements of one model whose clips and base are at the same moment are given one palette made once, and
/// one that differs in what it is made of is not given it.
#[test]
fn placements_in_the_same_pose_share_one_palette() {
    let model = bar();
    let mut cache = PaletteCache::default();
    cache.next_frame();
    let held = AnimationPlayer::held(0);
    let mut same: Vec<_> = (0..50)
        .map(|_| started(&model, MacroAnimMode::Loop, 0.0))
        .collect();
    let first = cache.palette(&mut same[0], 0, &model, &held, 0.8).unwrap();
    for q in &mut same[1..] {
        let next = cache.palette(q, 0, &model, &held, 0.8).unwrap();
        assert!(Arc::ptr_eq(&first, &next));
    }
    assert_eq!(cache.made, 1);
    // A clip started later is not at the same moment, another model number is another palette, and so is
    // another base.
    let mut later = started(&model, MacroAnimMode::Loop, 0.1);
    let other = cache.palette(&mut later, 0, &model, &held, 0.8).unwrap();
    assert!(!Arc::ptr_eq(&first, &other));
    let other_model = cache.palette(&mut same[0], 1, &model, &held, 0.8).unwrap();
    assert!(!Arc::ptr_eq(&first, &other_model));
    let looping = AnimationPlayer::looping(0, 0.0);
    let other_base = cache
        .palette(&mut same[0], 0, &model, &looping, 0.8)
        .unwrap();
    assert!(!Arc::ptr_eq(&first, &other_base));
    assert_eq!(cache.made, 4);
    // The same moment reached by another way: a loop started whole turns of its clip (1.5 s) earlier is at the same
    // time into it, and a clip held at its end is the same from any time after it.
    let mut turned = started(&model, MacroAnimMode::Loop, -3.0);
    let again = cache.palette(&mut turned, 0, &model, &held, 0.75).unwrap();
    let mut plain = started(&model, MacroAnimMode::Loop, 0.0);
    let want = plain.palette(&model, &held, 0.75).unwrap();
    assert_eq!(bits(&want), bits(&again));
    for (a, b) in [(20.0, 30.0), (30.0, 40.0)] {
        let (mut x, mut y) = (
            started(&model, MacroAnimMode::Stay, 0.0),
            started(&model, MacroAnimMode::Stay, 0.0),
        );
        let first = cache.palette(&mut x, 0, &model, &held, a).unwrap();
        let second = cache.palette(&mut y, 0, &model, &held, b).unwrap();
        assert!(Arc::ptr_eq(&first, &second), "{a} and {b}");
        assert_eq!(bits(&first), bits(&x.palette(&model, &held, a).unwrap()));
    }
}

/// T09-770: a palette that is still the same in the next frame (a clip held at its end over a held base) is not made
/// again, and one that moves is; what is not asked for for a frame is forgotten.
#[test]
fn a_palette_that_has_not_changed_is_not_made_again() {
    let model = bar();
    let held = AnimationPlayer::held(0);
    let mut cache = PaletteCache::default();
    let mut stay = started(&model, MacroAnimMode::Stay, 0.0);
    let mut spin = started(&model, MacroAnimMode::Loop, 0.0);
    let mut previous = Vec::new();
    for frame in 0..5 {
        cache.next_frame();
        let now = 5.0 + frame as f32 * 0.016;
        let still = cache.palette(&mut stay, 0, &model, &held, now).unwrap();
        cache.palette(&mut spin, 0, &model, &held, now).unwrap();
        previous.push(still);
    }
    // Five frames: the held one once, the turning one every time.
    assert_eq!(cache.made, 1 + 5);
    assert!(previous.windows(2).all(|w| Arc::ptr_eq(&w[0], &w[1])));
    // Not asked for in a frame: made again when it is next.
    cache.next_frame();
    cache.next_frame();
    cache.palette(&mut stay, 0, &model, &held, 6.0).unwrap();
    assert_eq!(cache.made, 1 + 5 + 1);
}

/// T09-905: a static model that starts by itself is among those whose clips play effects, and its slot goes with its pose
/// and not with its stretch.
#[test]
fn a_static_models_clip_and_slot_are_there_for_its_effects() {
    use ss2_core::math::Vec3;

    const BALLOON: &str = "Content/SeriousSam2/Models/Balloon.mdl";
    let text = |v: &str| ss2_sim::RecordValue::Text(v.into());
    let record = ss2_sim::Record {
        placement: Some(ss2_sim::Transform::from_translation([5.0, 0.0, 0.0])),
        ..ss2_sim::Record::new(1, "CStaticModelEntity")
    }
    .member("CStaticModelProperties", "1", text(BALLOON))
    .member("CStaticModelProperties", "8", text("Turn"));
    let mut world = GameplayWorld::new();
    let id = world.spawn_records(&[record]).entities[0].1.unwrap();
    let clips = ss2_game::model_clips::ModelClips::with_clips([("Turn".to_owned(), 1.5)]);
    world.set_static_model_clips(id, Arc::new(clips));
    let far = Vec3::splat(1.0e6);
    for _ in 0..61 {
        world.think_triggers(1.0 / 60.0, far);
    }
    assert!(static_playing(&world, |_| false).is_empty());
    let playing = static_playing(&world, |model| model == BALLOON);
    assert_eq!(playing.len(), 1);
    let now = &playing[0];
    assert_eq!((now.id, now.clip, now.pass), (id, "Turn", 0));
    assert!(
        now.looped && (now.phase - 1.0).abs() < 0.05,
        "{}",
        now.phase
    );
    let running: Vec<_> = running(&world, id, STATIC_MODEL_FADE).collect();
    assert_eq!((running.len(), running[0].since), (1, now.phase));

    let mut model = ss2_world::scene::test_skinned_bar_with_attachment();
    model.animations = bar().animations;
    let models = [model];
    let target = StaticTarget {
        first: 0,
        parts: 1,
        model: 0,
        base: base(),
        transform: Mat4::from_scale_rotation_translation(
            Vec3::splat(4.0),
            Quat::IDENTITY,
            Vec3::new(5.0, 0.0, 0.0),
        ),
    };
    let mut draw = ScriptDraw {
        targets: Some(StaticTargets {
            by_entity: BTreeMap::from([(id, target)]),
            palettes: PaletteCache::default(),
        }),
        ..ScriptDraw::default()
    };
    let slot = SlotAt {
        attachment: Some("muzzle".into()),
        local: Mat4::IDENTITY,
    };
    let at = |draw: &ScriptDraw| {
        let matrix = draw.slot_matrix(&models, &world, id, &slot, 1.0).unwrap();
        matrix.to_scale_rotation_translation()
    };
    let (scale, still, place) = at(&draw);
    assert!((scale - Vec3::ONE).length() < 1e-4, "{scale}");
    assert!((place.x - 5.0).abs() < 1e-3 && place.y > 1.0, "{place}");
    let listed = world.macro_animations(id);
    let queue = draw.anims.queues.entry(id).or_default();
    queue.sync(&models[0], listed, 1.0, 1.0, 0.0);
    let (_, turned, _) = at(&draw);
    assert!(turned.angle_between(still) > 1.0, "it turns with the clip");
}
