use std::sync::Arc;

use ss2_format_cb::{Graph, ShootAction};

use super::*;
use crate::enemy_attacks::{MeleeBlast, ShootAnim};
use crate::model_clips::{BlastEvent, Clip, ClipTable, ModelClips};
use crate::projectile::{DamageType, Pair};
use ss2_core::math::Vec3;

// ---- helpers -------------------------------------------------------------------------------------

const DT: f32 = 1.0 / 60.0;

fn projectile(speed: f32) -> ProjectileClass {
    ProjectileClass {
        push: None,
        shot_down: Default::default(),
        piercing: Default::default(),
        body: crate::free_body::Surface::DEFAULT,
        source: crate::combat_fx::ProjectileSource::NONE,
        falls_under_gravity: false,
        mass: 0.0,
        homing: false,
        add_shooter_velocity: false,
        horizontal_launch: false,
        flying_speed: speed,
        life_time: 5.0,
        ignore_launcher_period: 0.0,
        dont_explode_period: 0.0,
        explodes_on_first_touch: true,
        explodes_on_puppets: true,
        direct_damage: Pair::flat(7.0),
        area_damage: Pair::flat(0.0),
        damage_hotspot: Pair::flat(0.0),
        damage_falloff: Pair::flat(0.0),
        damage_type: DamageType::Unset,
        range_damage_owner_multiplier: 1.0,
        direct_damage_owner_multiplier: 1.0,
        stop_seeking_distance: 0.0,
        seeking_angular_velocity_deg: 0.0,
        min_power_seeking_ratio: 0.0,
        seek: crate::projectile::SeekParams::default(),
    }
}

fn ctx() -> ExecContext {
    ExecContext {
        horizontal_distance: Some(2.0),
        foe_visible: true,
        foe_distance: Some(2.0),
        melee_slack: 1.0,
        melee_busy: 1.0,
        foe_angle_deg: Some(0.0),
        ..ExecContext::default()
    }
}

/// A draw of one shot count and the stop flag.
fn draw(count: i32, stop: bool) -> ShootDraw {
    ShootDraw { count, stop }
}

fn blast(kind: BlastKind, id: &str, seconds: f32) -> BlastEvent {
    BlastEvent {
        first_pass_only: false,
        kind,
        id: id.into(),
        seconds,
        period: 0.0,
        places: Vec::new(),
    }
}

/// A model whose clips are given with their attack events, the terms and plain names resolved.
fn clips(list: Vec<Clip>, terms: &[&str], plain: &[&str], lerp: f32) -> SharedClips {
    let model = ModelClips::with_full_clips(list);
    Arc::new(ClipTable::new(&model, terms.iter().copied()).with_plain(
        &model,
        plain.iter().copied(),
        lerp,
    ))
}

fn clip(name: &str, seconds: f32, blasts: Vec<BlastEvent>) -> Clip {
    Clip {
        name: name.into(),
        seconds,
        blasts,
    }
}

/// A rng that hands out `values` in turn.
struct Seq(Vec<f32>, usize);

impl UnitRng for Seq {
    fn next_unit(&mut self) -> f32 {
        let v = self.0[self.1 % self.0.len()];
        self.1 += 1;
        v
    }
}

fn attack() -> MeleeAttack {
    MeleeAttack {
        range: 3.0,
        damage: 15.0,
    }
}

fn swing() -> MeleeSwing {
    MeleeSwing {
        animation: "Swing".into(),
        blasts: vec![
            MeleeBlast::new("Blast", 3.0, 15.0),
            MeleeBlast::new("Blast02", 2.0, 7.0),
        ],
    }
}

fn swing_clips() -> SharedClips {
    clips(
        vec![clip(
            "Swing",
            1.0,
            vec![
                blast(BlastKind::Melee, "Blast", 0.4),
                blast(BlastKind::Melee, "Blast02", 0.6),
                blast(BlastKind::Melee, "Nowhere", 0.7),
            ],
        )],
        &["Swing"],
        &[],
        0.2,
    )
}

/// Run `advance` in 1/60 s steps with the context of each step; the times a [`Fire`] came out and
/// the time the behaviour ended.
fn run_melee(run: &mut MeleeRun, ctx_at: impl Fn(f32) -> ExecContext) -> (Vec<(f32, Fire)>, f32) {
    let mut fires = Vec::new();
    for i in 1..=600 {
        let t = i as f32 * DT;
        let step = run.advance(DT, &ctx_at(t));
        assert!(step.halt, "the puppet stands still for the whole swing");
        fires.extend(step.fires.into_iter().map(|f| (t, f)));
        if step.done {
            return (fires, t);
        }
    }
    panic!("the swing never ended");
}

// ---- the swing -----------------------------------------------------------------------------------

#[test]
fn a_swing_is_refused_when_the_foe_cannot_be_seen() {
    let hidden = ExecContext {
        foe_visible: false,
        ..ctx()
    };
    let mut rng = Seq(vec![0.5], 0);
    assert!(
        MeleeRun::start(
            &attack(),
            Some(&swing()),
            Some(&swing_clips()),
            &mut rng,
            &hidden
        )
        .is_none()
    );
    assert!(MeleeRun::start(&attack(), None, None, &mut rng, &ctx()).is_some());
}

#[test]
fn the_blow_lands_at_the_animations_event_and_the_swing_lasts_the_clip_less_the_blend() {
    let mut rng = Seq(vec![0.5], 0);
    let mut run = MeleeRun::start(
        &attack(),
        Some(&swing()),
        Some(&swing_clips()),
        &mut rng,
        &ctx(),
    )
    .unwrap();
    assert_eq!(run.clip(), Some("Swing"));
    let (fires, end) = run_melee(&mut run, |_| ctx());
    // The blasts of the ids the swing has, each at its event; the unknown id lands nothing.
    assert_eq!(fires.len(), 2, "{fires:?}");
    assert!(matches!(fires[0].1, Fire::Melee { damage, .. } if damage == 15.0));
    assert!(matches!(fires[1].1, Fire::Melee { damage, .. } if damage == 7.0));
    assert!((fires[0].0 - 0.4).abs() < 2.0 * DT, "{}", fires[0].0);
    assert!((fires[1].0 - 0.6).abs() < 2.0 * DT, "{}", fires[1].0);
    // 1.0 s clip less the 0.2 s blend.
    assert!((end - 0.8).abs() < 2.0 * DT, "{end}");
}

#[test]
fn a_foe_that_stepped_out_of_reach_before_the_blow_is_not_hit() {
    let mut rng = Seq(vec![0.5], 0);
    let start = |rng: &mut Seq| {
        MeleeRun::start(&attack(), Some(&swing()), Some(&swing_clips()), rng, &ctx()).unwrap()
    };
    // Close at the start, far when the blow lands: a miss.
    let (fires, _) = run_melee(&mut start(&mut rng), |t| ExecContext {
        foe_distance: Some(if t < 0.3 { 2.0 } else { 9.0 }),
        ..ctx()
    });
    assert!(fires.is_empty(), "{fires:?}");
    // 3.5 m: inside the first blast (3 + 1 slack) and outside the second (2 + 1).
    let (fires, _) = run_melee(&mut start(&mut rng), |_| ExecContext {
        foe_distance: Some(3.5),
        ..ctx()
    });
    assert!(
        matches!(fires.iter().map(|f| f.1).collect::<Vec<_>>()[..], [Fire::Melee { damage, .. }] if damage == 15.0)
    );
    // No foe at all when it lands: nobody to hit.
    let (fires, _) = run_melee(&mut start(&mut rng), |_| ExecContext {
        foe_distance: None,
        ..ctx()
    });
    assert!(fires.is_empty());
}

#[test]
fn a_clip_without_a_melee_event_hurts_nobody() {
    let table = clips(vec![clip("Swing", 1.0, vec![])], &["Swing"], &[], 0.2);
    let mut rng = Seq(vec![0.5], 0);
    let mut run =
        MeleeRun::start(&attack(), Some(&swing()), Some(&table), &mut rng, &ctx()).unwrap();
    let (fires, end) = run_melee(&mut run, |_| ctx());
    assert!(fires.is_empty());
    assert!((end - 0.8).abs() < 2.0 * DT);
    // A model that lacks the clip: nothing plays, the swing is over at once.
    let table = clips(vec![], &["Swing"], &[], 0.2);
    let mut run =
        MeleeRun::start(&attack(), Some(&swing()), Some(&table), &mut rng, &ctx()).unwrap();
    assert_eq!(run.clip(), None);
    let (fires, end) = run_melee(&mut run, |_| ctx());
    assert!(fires.is_empty());
    assert!(end <= 2.0 * DT);
}

#[test]
fn a_swing_with_no_clips_is_the_stand_in_with_the_blow_in_the_middle() {
    let mut rng = Seq(vec![0.5], 0);
    let mut run = MeleeRun::start(&attack(), None, None, &mut rng, &ctx()).unwrap();
    assert_eq!(run.clip(), None);
    let (fires, end) = run_melee(&mut run, |_| ctx());
    assert_eq!(fires.len(), 1);
    assert!((fires[0].0 - 0.5).abs() < 2.0 * DT);
    assert!((end - 1.0).abs() < 2.0 * DT);
}

// ---- the draws of CBAShoot -----------------------------------------------------------------------

fn shoot_action(min: i32, max: i32) -> ShootAction {
    ShootAction {
        id: "Shoot".into(),
        min_shoots: min,
        max_shoots: max,
        while_moving_over_distance: None,
        while_moving_over_area: None,
        count_over_distance: None,
        count_over_area: None,
    }
}

#[test]
fn the_shot_count_is_drawn_between_the_minimum_and_the_maximum() {
    let action = shoot_action(2, 4);
    let counts: Vec<i32> = [0.0, 0.34, 0.67, 0.999]
        .iter()
        .map(|&u| draw_shoot(&action, 0.5, 0.5, &mut Seq(vec![u, 0.5], 0)).count)
        .collect();
    assert_eq!(counts, [2, 3, 4, 4]);
    // At least one shot, even from a record that asks for none.
    assert_eq!(
        draw_shoot(&shoot_action(0, 0), 0.5, 0.5, &mut Seq(vec![0.5], 0)).count,
        1
    );
    // A maximum below the minimum is the minimum.
    assert_eq!(
        draw_shoot(&shoot_action(3, 1), 0.5, 0.5, &mut Seq(vec![0.9], 0)).count,
        3
    );
    // A count multiplier graph scales the draw.
    let mut scaled = shoot_action(4, 4);
    scaled.count_over_distance = Some(Graph::Constant(0.5));
    assert_eq!(
        draw_shoot(&scaled, 0.5, 0.5, &mut Seq(vec![0.5], 0)).count,
        2
    );
}

#[test]
fn the_puppet_stops_to_shoot_unless_the_shoot_while_moving_graph_says_otherwise() {
    // No graph: p = 0, it always stops.
    let plain = shoot_action(1, 1);
    for u in [0.0, 0.5, 0.99] {
        assert!(draw_shoot(&plain, 0.5, 0.5, &mut Seq(vec![0.5, u], 0)).stop);
    }
    // p = 0.75 over the distance ratio: it stops when the draw is at most 0.25.
    let mut moving = shoot_action(1, 1);
    moving.while_moving_over_distance = Some(Graph::Constant(0.75));
    assert!(draw_shoot(&moving, 0.5, 0.5, &mut Seq(vec![0.5, 0.2], 0)).stop);
    assert!(!draw_shoot(&moving, 0.5, 0.5, &mut Seq(vec![0.5, 0.3], 0)).stop);
    // p = 1 never stops, p over 1 is clamped.
    moving.while_moving_over_distance = Some(Graph::Constant(3.0));
    assert!(!draw_shoot(&moving, 0.5, 0.5, &mut Seq(vec![0.5, 0.01], 0)).stop);
    // The graph reads the ratio: a ramp from "walks" at 0 to "stops" at 1.
    moving.while_moving_over_distance = Some(Graph::Linear {
        x_scale: 1.0,
        y_scale: 1.0,
        points: vec![(0.0, 1.0), (1.0, 0.0)],
    });
    assert!(!draw_shoot(&moving, 0.0, 0.5, &mut Seq(vec![0.5, 0.01], 0)).stop);
    assert!(draw_shoot(&moving, 1.0, 0.5, &mut Seq(vec![0.5, 0.5], 0)).stop);
    // Over the area ratio when there is no distance graph.
    let mut area = shoot_action(1, 1);
    area.while_moving_over_area = Some(Graph::Constant(1.0));
    assert!(!draw_shoot(&area, 0.5, 0.5, &mut Seq(vec![0.5, 0.5], 0)).stop);
}

// ---- the series ----------------------------------------------------------------------------------

fn process() -> ShootAttack {
    ShootAttack {
        start_distance: -1.0,
        wait_before: 0.0,
        aim_time: 0.0,
        wait_after: 0.0,
        blast_count: 1,
        projectile: Some(projectile(40.0)),
        bullets: None,
    }
}

fn anim(id: &str) -> ShootAnim {
    ShootAnim {
        id: id.into(),
        looping: false,
        period: -1.0,
        scale_speed: false,
        snap: false,
    }
}

fn series() -> ShootSeries {
    ShootSeries {
        start_distance: -1.0,
        max_wait: 10.0,
        stop_angle: -1.0,
        skip_look_pause: true,
        animations: vec![anim("Fire")],
        blasts: vec![ShootBlast::new("Blast", Some(projectile(40.0)), None)],
        ..ShootSeries::default()
    }
}

fn shot_clips() -> SharedClips {
    clips(
        vec![
            clip("Fire", 0.4, vec![blast(BlastKind::Shoot, "Blast", 0.1)]),
            clip("Prepare", 0.3, vec![]),
            clip("Aim", 0.9, vec![]),
            clip("Leave", 0.25, vec![]),
            clip("Reload", 0.15, vec![]),
        ],
        &[],
        &["Fire", "Prepare", "Aim", "Leave", "Reload"],
        0.0,
    )
}

struct Outcome {
    /// `(time, fire)`.
    fires: Vec<(f32, Fire)>,
    end: Option<f32>,
    /// The first step that halted the puppet and the first that did not, as times.
    moved_until: Option<f32>,
    halted_from: Option<f32>,
}

fn run_series(run: &mut ShootRun, seconds: f32, ctx_at: impl Fn(f32) -> ExecContext) -> Outcome {
    let mut out = Outcome {
        fires: Vec::new(),
        end: None,
        moved_until: None,
        halted_from: None,
    };
    let steps = (seconds / DT) as usize;
    for i in 1..=steps {
        let t = i as f32 * DT;
        let step = run.advance(DT, &ctx_at(t));
        if step.halt {
            out.halted_from.get_or_insert(t);
        } else {
            out.moved_until = Some(t);
        }
        out.fires.extend(step.fires.into_iter().map(|f| (t, f)));
        if step.done {
            out.end = Some(t);
            return out;
        }
    }
    out
}

fn start_series(s: ShootSeries, count: i32, stop: bool) -> ShootRun {
    ShootRun::start(
        &process(),
        Some(&s),
        Some(&shot_clips()),
        draw(count, stop),
        &ctx(),
    )
    .unwrap()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 2.0 * DT
}

#[test]
fn a_series_makes_exactly_the_drawn_number_of_shots_each_at_its_clips_event() {
    for count in [1, 2, 3, 5] {
        let mut run = start_series(series(), count, true);
        let out = run_series(&mut run, 20.0, |_| ctx());
        assert_eq!(out.fires.len(), count as usize, "{count} shots");
        // Each shot is the 0.4 s clip with the event 0.1 s in.
        for (k, (t, fire)) in out.fires.iter().enumerate() {
            assert!(near(*t, 0.1 + 0.4 * k as f32), "shot {k} at {t}");
            assert!(matches!(fire, Fire::Shoot { blast_count: 1, .. }));
        }
        assert!(near(out.end.unwrap(), 0.4 * count as f32), "{:?}", out.end);
    }
}

/// T09-276: each shot starts its clip again, a looping clip once, and the leave animation that
/// is the prepare clip inverted plays backwards.
#[test]
fn each_shot_starts_the_clip_again() {
    let starts = |s: ShootSeries| {
        let mut run = start_series(s, 3, true);
        let mut seen: Vec<(String, u64, f32)> = Vec::new();
        for _ in 0..(5.0 / DT) as usize {
            let step = run.advance(DT, &ctx());
            let play = run.clip_play();
            if let Some(clip) = run.clip()
                && seen.last().is_none_or(|l| l.1 != play.serial)
            {
                seen.push((clip.to_owned(), play.serial, play.speed));
            }
            if step.done {
                break;
            }
        }
        seen.into_iter().map(|l| (l.0, l.2)).collect::<Vec<_>>()
    };
    let fire = ("Fire".to_string(), 1.0);
    assert_eq!(starts(series()), vec![fire.clone(); 3]);
    let mut looping = series();
    looping.animations[0].looping = true;
    assert_eq!(starts(looping), vec![fire.clone()]);
    let mut inverted = series();
    inverted.prepare = "Prepare".into();
    inverted.unprepare_inverted = true;
    let played = starts(inverted);
    assert_eq!(played.first(), Some(&("Prepare".to_string(), 1.0)));
    assert_eq!(played.last(), Some(&("Prepare".to_string(), -1.0)));
    assert_eq!(played.len(), 5);
}

/// T09-849: a shot's clip starts at once unless the process says to blend into it, and so does
/// the aim clip.
#[test]
fn a_shot_and_its_aim_start_at_once_unless_the_file_blends_them() {
    for snap in [true, false] {
        let mut s = series();
        s.aim_animation = "Aim".into();
        s.aim_time = 0.2;
        s.aim_snap = snap;
        s.animations[0].snap = snap;
        let mut run = start_series(s, 1, true);
        let mut seen = Vec::new();
        for _ in 0..(2.0 / DT) as usize {
            let step = run.advance(DT, &ctx());
            if let Some(clip) = run.clip()
                && seen.last().is_none_or(|(c, _)| c != clip)
            {
                seen.push((clip.to_owned(), run.clip_play().snap));
            }
            if step.done {
                break;
            }
        }
        assert_eq!(seen, [("Aim".to_owned(), snap), ("Fire".to_owned(), snap)]);
    }
}

#[test]
fn the_pauses_and_animations_before_the_first_shot_take_their_own_time() {
    let mut s = series();
    s.wait_before = 0.3;
    s.prepare = "Prepare".into();
    s.aim_animation = "Aim".into();
    s.aim_time = 0.5;
    let mut run = start_series(s.clone(), 1, true);
    let out = run_series(&mut run, 20.0, |_| ctx());
    // 0.3 wait + 0.3 prepare clip + 0.5 aim time (not the 0.9 s clip) + 0.1 into the shot.
    assert!(
        near(out.fires[0].0, 0.3 + 0.3 + 0.5 + 0.1),
        "{:?}",
        out.fires
    );
    // An aim time with no aim animation is never used.
    s.aim_animation = String::new();
    let mut run = start_series(s, 1, true);
    let out = run_series(&mut run, 20.0, |_| ctx());
    assert!(near(out.fires[0].0, 0.3 + 0.3 + 0.1), "{:?}", out.fires);
}

#[test]
fn the_turn_to_the_foe_is_a_pause_unless_the_process_skips_it() {
    let mut s = series();
    s.skip_look_pause = false;
    let turning = ExecContext {
        turn_time: 0.5,
        ..ctx()
    };
    let mut run = ShootRun::start(
        &process(),
        Some(&s),
        Some(&shot_clips()),
        draw(1, true),
        &turning,
    )
    .unwrap();
    let out = run_series(&mut run, 20.0, |_| turning);
    assert!(near(out.fires[0].0, 0.5 + 0.1), "{:?}", out.fires);
    s.skip_look_pause = true;
    let mut run = ShootRun::start(
        &process(),
        Some(&s),
        Some(&shot_clips()),
        draw(1, true),
        &turning,
    )
    .unwrap();
    let out = run_series(&mut run, 20.0, |_| turning);
    assert!(near(out.fires[0].0, 0.1), "{:?}", out.fires);
}

#[test]
fn a_series_ends_only_once_the_look_is_back() {
    let end = |turn_time: f32, wait_after: f32| {
        let mut s = series();
        s.wait_after = wait_after;
        let turning = ExecContext { turn_time, ..ctx() };
        let mut run = start_series(s, 1, true);
        let mut t = 0.0;
        while !run.advance(0.01, &turning).done {
            t += 0.01;
            assert!(t < 20.0);
        }
        t
    };
    for wait_after in [0.0, 0.2] {
        let (still, turning): (f32, f32) = (end(0.0, wait_after), end(0.5, wait_after));
        assert!((turning - still - 0.5).abs() < 0.05, "{still} {turning}");
    }
}

#[test]
fn a_shoot_period_and_the_scaled_animation_speed_set_the_pace_of_the_shots() {
    let mut s = series();
    s.animations = vec![ShootAnim {
        id: "Fire".into(),
        looping: false,
        period: 0.2,
        scale_speed: true,
        snap: false,
    }];
    // The 0.4 s clip plays twice as fast: its event at 0.05 s, a shot every 0.2 s.
    let mut run = start_series(s.clone(), 3, true);
    let out = run_series(&mut run, 20.0, |_| ctx());
    let times: Vec<f32> = out.fires.iter().map(|f| f.0).collect();
    assert_eq!(times.len(), 3);
    for (k, t) in times.iter().enumerate() {
        assert!(near(*t, 0.05 + 0.2 * k as f32), "{times:?}");
    }
    assert!(near(out.end.unwrap(), 0.6));
    // A period without the scaling: the clip's own speed (event at 0.1) but a shot every 0.2 s,
    // so the second event is cut off by the next shot only if it is after the period.
    s.animations[0].scale_speed = false;
    let mut run = start_series(s, 2, true);
    let out = run_series(&mut run, 20.0, |_| ctx());
    let times: Vec<f32> = out.fires.iter().map(|f| f.0).collect();
    assert_eq!(times.len(), 2, "{times:?}");
    assert!(near(times[0], 0.1) && near(times[1], 0.3), "{times:?}");
}

#[test]
fn a_series_waits_for_the_foe_to_come_within_the_start_distance_and_gives_up_after_the_limit() {
    let mut s = series();
    s.start_distance = 20.0;
    s.max_wait = 3.0;
    // Far away: nothing for seconds, the puppet is not stopped (the draw said it moves).
    let mut run = start_series(s.clone(), 1, false);
    let far = ExecContext {
        horizontal_distance: Some(30.0),
        ..ctx()
    };
    let out = run_series(&mut run, 2.0, |_| far);
    assert!(out.fires.is_empty() && out.end.is_none());
    assert_eq!(out.halted_from, None, "walks while it waits");
    // The foe comes within the distance at 2.5 s: the next poll proceeds (at most 0.1 s later).
    let mut run = start_series(s.clone(), 1, false);
    let out = run_series(&mut run, 20.0, |t| ExecContext {
        horizontal_distance: Some(if t < 2.5 { 30.0 } else { 15.0 }),
        ..ctx()
    });
    assert!(
        out.fires[0].0 >= 2.5 + 0.1 - 1e-3 && out.fires[0].0 <= 2.5 + 0.1 + 0.11,
        "{:?}",
        out.fires
    );
    // It never does: after the limit the series gives up with nothing fired.
    let mut run = start_series(s.clone(), 1, false);
    let out = run_series(&mut run, 20.0, |_| far);
    assert!(out.fires.is_empty());
    let end = out.end.unwrap();
    assert!((3.0..3.3).contains(&end), "{end}");
    // The distance is the horizontal one, and equal is not nearer.
    let mut run = start_series(s.clone(), 1, true);
    let edge = ExecContext {
        horizontal_distance: Some(20.0),
        ..ctx()
    };
    assert!(run_series(&mut run, 2.0, |_| edge).fires.is_empty());
    // A puppet with no foe to measure shoots at once.
    let mut run = start_series(s, 1, true);
    let none = ExecContext {
        horizontal_distance: None,
        ..ctx()
    };
    assert!(!run_series(&mut run, 2.0, |_| none).fires.is_empty());
}

#[test]
fn the_stop_draw_and_must_stop_decide_whether_the_puppet_keeps_walking() {
    // Stop drawn: halted from the first step.
    let mut run = start_series(series(), 2, true);
    let out = run_series(&mut run, 5.0, |_| ctx());
    assert_eq!(out.moved_until, None);
    // Walking drawn, the process does not insist: it walks through the whole series.
    let mut run = start_series(series(), 2, false);
    let out = run_series(&mut run, 5.0, |_| ctx());
    assert_eq!(out.halted_from, None, "never halts");
    assert!(out.moved_until.is_some());
    // Walking drawn but `sp_bMustStopToShoot`: walks while waiting for the distance, then stops.
    let mut s = series();
    s.start_distance = 20.0;
    s.must_stop = true;
    let mut run = start_series(s, 2, false);
    let out = run_series(&mut run, 20.0, |t| ExecContext {
        horizontal_distance: Some(if t < 1.0 { 30.0 } else { 10.0 }),
        ..ctx()
    });
    let halted = out.halted_from.unwrap();
    assert!((1.0..1.3).contains(&halted), "{halted}");
    assert!(out.moved_until.unwrap() < halted);
    assert_eq!(out.fires.len(), 2);
}

#[test]
fn a_foe_off_to_the_side_ends_the_series_when_the_process_has_a_stop_angle() {
    let mut s = series();
    s.stop_angle = 90.0;
    let side = ExecContext {
        foe_angle_deg: Some(120.0),
        ..ctx()
    };
    let mut run = start_series(s.clone(), 3, true);
    let out = run_series(&mut run, 10.0, |_| side);
    assert!(out.fires.is_empty(), "{:?}", out.fires);
    assert!(out.end.is_some());
    // Within the angle it shoots; the angle is tested before every shot.
    let mut run = start_series(s, 3, true);
    let out = run_series(&mut run, 10.0, |t| ExecContext {
        foe_angle_deg: Some(if t < 0.5 { 10.0 } else { 120.0 }),
        ..ctx()
    });
    assert_eq!(out.fires.len(), 2, "shots at 0.1 and 0.5: {:?}", out.fires);
}

#[test]
fn a_looping_clip_starts_once_and_its_events_recur_each_pass() {
    let table = clips(
        vec![clip(
            "Loop",
            0.2,
            vec![blast(BlastKind::Shoot, "Blast", 0.05)],
        )],
        &[],
        &["Loop"],
        0.0,
    );
    let mut s = series();
    s.animations = vec![ShootAnim {
        id: "Loop".into(),
        looping: true,
        period: -1.0,
        scale_speed: false,
        snap: false,
    }];
    let mut run =
        ShootRun::start(&process(), Some(&s), Some(&table), draw(3, true), &ctx()).unwrap();
    let out = run_series(&mut run, 10.0, |_| ctx());
    let times: Vec<f32> = out.fires.iter().map(|f| f.0).collect();
    assert_eq!(times.len(), 3, "{times:?}");
    for (k, t) in times.iter().enumerate() {
        assert!(near(*t, 0.05 + 0.2 * k as f32), "{times:?}");
    }
    assert!(near(out.end.unwrap(), 0.6), "{:?}", out.end);
}

#[test]
fn the_shoot_animation_follows_the_blast_events_fired_so_far() {
    let table = clips(
        vec![
            clip("FireA", 0.2, vec![blast(BlastKind::Shoot, "Blast", 0.05)]),
            clip("FireB", 0.3, vec![blast(BlastKind::Shoot, "Blast", 0.05)]),
        ],
        &[],
        &["FireA", "FireB"],
        0.0,
    );
    let mut s = series();
    s.animations = vec![anim("FireA"), anim("FireB")];
    let mut run =
        ShootRun::start(&process(), Some(&s), Some(&table), draw(4, true), &ctx()).unwrap();
    let mut played = Vec::new();
    for _ in 0..(3.0 / DT) as usize {
        let step = run.advance(DT, &ctx());
        if played.last().map(String::as_str) != run.clip() {
            played.extend(run.clip().map(str::to_string));
        }
        if step.done {
            break;
        }
    }
    assert_eq!(played, ["FireA", "FireB", "FireA", "FireB"]);
}

#[test]
fn a_blast_that_is_not_in_the_process_fires_nothing_and_two_blasts_fire_in_event_order() {
    let table = clips(
        vec![clip(
            "Fire",
            0.4,
            vec![
                blast(BlastKind::Shoot, "Left", 0.05),
                blast(BlastKind::Shoot, "Typo", 0.1),
                blast(BlastKind::Shoot, "Right", 0.15),
            ],
        )],
        &[],
        &["Fire"],
        0.0,
    );
    let mut s = series();
    s.blasts = vec![
        ShootBlast::new("Right", Some(projectile(11.0)), None),
        ShootBlast::new("Left", Some(projectile(22.0)), None),
    ];
    let mut run =
        ShootRun::start(&process(), Some(&s), Some(&table), draw(1, true), &ctx()).unwrap();
    let out = run_series(&mut run, 5.0, |_| ctx());
    let speeds: Vec<f32> = out
        .fires
        .iter()
        .map(|(_, f)| match f {
            Fire::Shoot { projectile, .. } => projectile.flying_speed,
            Fire::Melee { .. } | Fire::Bullets { .. } | Fire::Touch { .. } => unreachable!(),
        })
        .collect();
    assert_eq!(speeds, [22.0, 11.0], "Left then Right, the typo nothing");
}

#[test]
fn a_clip_with_no_shoot_event_fires_nothing_but_the_series_still_runs_its_course() {
    let table = clips(vec![clip("Fire", 0.4, vec![])], &[], &["Fire"], 0.0);
    let mut run = ShootRun::start(
        &process(),
        Some(&series()),
        Some(&table),
        draw(2, true),
        &ctx(),
    )
    .unwrap();
    let out = run_series(&mut run, 5.0, |_| ctx());
    assert!(out.fires.is_empty());
    assert!(near(out.end.unwrap(), 0.8));
}

#[test]
fn the_leave_animation_and_the_wait_after_close_the_series() {
    let mut s = series();
    s.reload = "Leave".into();
    s.wait_after = 0.5;
    let mut run = start_series(s.clone(), 1, true);
    let out = run_series(&mut run, 10.0, |_| ctx());
    // 0.4 shot + 0.25 leave clip (blend 0) + 0.5 wait.
    assert!(near(out.end.unwrap(), 0.4 + 0.25 + 0.5), "{:?}", out.end);
    // The prepare clip backwards instead when the process says so.
    s.prepare = "Prepare".into();
    s.unprepare_inverted = true;
    let mut run = start_series(s, 1, true);
    let out = run_series(&mut run, 10.0, |_| ctx());
    assert!(
        near(out.end.unwrap(), 0.3 + 0.4 + 0.3 + 0.5),
        "prepare, shot, unprepare, wait: {:?}",
        out.end
    );
    // A consecutive-reload clip between the shots.
    let mut s = series();
    s.consecutive_reload = "Reload".into();
    let mut run = start_series(s, 2, true);
    let out = run_series(&mut run, 10.0, |_| ctx());
    // Shot one ends at 0.4, the reload clip 0.15 s, shot two starts at 0.55 and fires 0.1 s in.
    assert!(near(out.fires[1].0, 0.4 + 0.15 + 0.1), "{:?}", out.fires);
}

#[test]
fn a_series_is_refused_when_the_foe_cannot_be_seen_unless_the_process_shoots_unseen_foes() {
    let hidden = ExecContext {
        foe_visible: false,
        ..ctx()
    };
    let table = shot_clips();
    assert!(
        ShootRun::start(
            &process(),
            Some(&series()),
            Some(&table),
            draw(1, true),
            &hidden
        )
        .is_none()
    );
    let mut s = series();
    s.shoot_unseen = true;
    assert!(ShootRun::start(&process(), Some(&s), Some(&table), draw(1, true), &hidden).is_some());
}

#[test]
fn a_process_with_no_shoot_animation_ends_at_once_without_firing() {
    let mut s = series();
    s.animations.clear();
    let mut run = start_series(s, 3, true);
    let out = run_series(&mut run, 5.0, |_| ctx());
    assert!(out.fires.is_empty());
    assert!(out.end.unwrap() < 0.1);
}

#[test]
fn with_no_clips_every_blast_leaves_when_a_shot_starts_and_a_shot_takes_its_period() {
    // A hand-built process: no series record, no clips (the stand-in).
    let mut p = process();
    p.blast_count = 2;
    p.wait_before = 0.1;
    let mut run = ShootRun::start(&p, None, None, draw(3, true), &ctx()).unwrap();
    let out = run_series(&mut run, 10.0, |_| ctx());
    // Two blasts per shot, three shots, one every MIN_SHOOT_COOLDOWN.
    assert_eq!(out.fires.len(), 6, "{:?}", out.fires);
    assert!(near(out.fires[0].0, 0.1) && near(out.fires[1].0, 0.1));
    assert!(near(out.fires[2].0, 0.1 + MIN_SHOOT_COOLDOWN));
    assert!(near(out.end.unwrap(), 0.1 + 3.0 * MIN_SHOOT_COOLDOWN));
}

#[test]
fn the_same_series_runs_the_same_way_twice_whatever_the_step() {
    let go = |dt: f32| {
        let mut s = series();
        s.wait_before = 0.25;
        s.wait_after = 0.35;
        let mut run = start_series(s, 3, true);
        let mut fires = Vec::new();
        let mut t = 0.0;
        loop {
            t += dt;
            let step = run.advance(dt, &ctx());
            fires.extend(step.fires.iter().map(|_| t));
            if step.done || t > 20.0 {
                return (fires, t);
            }
        }
    };
    let (a, end_a) = go(1.0 / 60.0);
    let (b, end_b) = go(1.0 / 60.0);
    assert_eq!((&a, end_a), (&b, end_b));
    // A different step reaches the same sequence at nearly the same times.
    let (c, end_c) = go(1.0 / 30.0);
    assert_eq!(a.len(), c.len());
    assert!((end_a - end_c).abs() < 0.06, "{end_a} vs {end_c}");
}

// ---- the geometry of an attack (T09-113) -------------------------------------------------------

fn placed(name: &str, at: Vec3) -> (String, crate::model_attach::Placement) {
    (
        name.to_string(),
        crate::model_attach::Placement::new(at, ss2_core::math::Quat::IDENTITY),
    )
}

fn blast_at(
    kind: BlastKind,
    id: &str,
    seconds: f32,
    places: Vec<(String, crate::model_attach::Placement)>,
) -> BlastEvent {
    BlastEvent {
        first_pass_only: false,
        places,
        ..blast(kind, id, seconds)
    }
}

#[test]
fn a_shot_carries_the_attachment_of_its_blast_where_the_clip_has_it_at_the_event() {
    let clips = clips(
        vec![clip(
            "Fire",
            0.4,
            vec![blast_at(
                BlastKind::Shoot,
                "Blast",
                0.1,
                vec![
                    placed("Barrel01", Vec3::new(0.0, 1.5, -0.5)),
                    placed("Barrel02", Vec3::new(9.0, 9.0, 9.0)),
                ],
            )],
        )],
        &[],
        &["Fire"],
        0.0,
    );
    let mut run = ShootRun::start(
        &process(),
        Some(&series()),
        Some(&clips),
        draw(1, true),
        &ctx(),
    )
    .unwrap();
    let out = run_series(&mut run, 5.0, |_| ctx());
    let Fire::Shoot { aim, .. } = out.fires[0].1 else {
        panic!("a projectile");
    };
    assert_eq!(aim.origin.unwrap().position, Vec3::new(0.0, 1.5, -0.5));
    // A blast naming another attachment leaves from that one.
    let mut s = series();
    s.blasts[0].attachment = "Barrel02".into();
    let mut run =
        ShootRun::start(&process(), Some(&s), Some(&clips), draw(1, true), &ctx()).unwrap();
    let out = run_series(&mut run, 5.0, |_| ctx());
    let Fire::Shoot { aim, .. } = out.fires[0].1 else {
        panic!("a projectile");
    };
    assert_eq!(aim.origin.unwrap().position, Vec3::new(9.0, 9.0, 9.0));
    // A blast naming an attachment the model has not leaves with no origin (the caller's eye).
    s.blasts[0].attachment = "Nowhere".into();
    let mut run =
        ShootRun::start(&process(), Some(&s), Some(&clips), draw(1, true), &ctx()).unwrap();
    let out = run_series(&mut run, 5.0, |_| ctx());
    let Fire::Shoot { aim, .. } = out.fires[0].1 else {
        panic!("a projectile");
    };
    assert_eq!(aim.origin, None);
}

#[test]
fn the_ratio_over_consecutive_shots_runs_from_the_first_shot_to_the_last() {
    let mut run = start_series(series(), 5, true);
    let out = run_series(&mut run, 20.0, |_| ctx());
    let ratios: Vec<f32> = out
        .fires
        .iter()
        .map(|(_, f)| match f {
            Fire::Shoot { aim, .. } => aim.ratio,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(ratios, [0.0, 0.25, 0.5, 0.75, 1.0]);
    // A series of one is 0, not a division by zero.
    let mut run = start_series(series(), 1, true);
    let out = run_series(&mut run, 20.0, |_| ctx());
    assert!(matches!(out.fires[0].1, Fire::Shoot { aim, .. } if aim.ratio == 0.0));
}

#[test]
fn a_blow_with_a_known_attachment_is_left_to_the_world_to_measure() {
    use crate::enemy_bullets::PlayerBody;
    // The swing's fist is 3 m in front of the model at the event; the model stands at x = 10.
    let clips = clips(
        vec![clip(
            "Swing",
            1.0,
            vec![
                blast_at(
                    BlastKind::Melee,
                    "Blast",
                    0.4,
                    vec![placed("Fist", Vec3::new(0.0, 1.0, -3.0))],
                ),
                blast_at(
                    BlastKind::Melee,
                    "Blast02",
                    0.6,
                    vec![placed("Fist", Vec3::new(0.0, 1.0, -3.0))],
                ),
            ],
        )],
        &["Swing"],
        &[],
        0.2,
    );
    let mut sw = swing();
    sw.blasts[0].attachment = "Fist".into();
    sw.blasts[1].attachment = "Fist".into();
    let model = ss2_core::math::Mat4::from_translation(Vec3::new(10.0, 0.0, 0.0));
    let body_at = |x: f32, z: f32| {
        Some(PlayerBody {
            feet: Vec3::new(x, 0.0, z),
            radius: 0.4,
            height: 2.0,
        })
    };
    let land = |foe_body| {
        let mut rng = Seq(vec![0.5], 0);
        let mut run =
            MeleeRun::start(&attack(), Some(&sw), Some(&clips), &mut rng, &ctx()).unwrap();
        let (fires, _) = run_melee(&mut run, |_| ExecContext {
            model,
            foe_body,
            // The old stand-in measure would say far: the eye-to-foe reach is 50 m.
            foe_distance: Some(50.0),
            ..ctx()
        });
        fires
    };
    // With the fist's place known every blast is handed on with its radius: who it reaches, the
    // foe or a neighbour, is measured by the play session (T09-822).
    let fires = land(body_at(10.0, 20.0));
    assert_eq!(fires.len(), 2, "{fires:?}");
    assert!(
        matches!(fires[0].1, Fire::Melee { damage, blow } if damage == 15.0 && blow.radius == 3.0)
    );
}

/// T09-868: the fist of a swing and the barrel of a shot are where the upper body is turned at that moment, not where the
/// clip alone has them.
#[test]
fn a_fist_and_a_barrel_go_with_the_turned_body() {
    let quarter = crate::spine_look::Aiming {
        model: std::f32::consts::FRAC_PI_2,
        bend: (0.0, 0.0),
    };
    let turned = ExecContext {
        aiming: quarter,
        ..ctx()
    };
    let at = Vec3::new(0.0, 1.5, -2.0);
    let want = Vec3::new(-2.0, 1.5, 0.0);
    let blast = |kind, clip_name| {
        let places = vec![placed("Fist", at)];
        clips(
            vec![clip(
                clip_name,
                0.4,
                vec![blast_at(kind, "Blast", 0.1, places)],
            )],
            &[clip_name],
            &[clip_name],
            0.0,
        )
    };
    let mut sw = swing();
    sw.blasts[0].attachment = "Fist".into();
    let table = blast(BlastKind::Melee, "Swing");
    let mut rng = Seq(vec![0.5], 0);
    let mut run = MeleeRun::start(&attack(), Some(&sw), Some(&table), &mut rng, &ctx()).unwrap();
    let (fires, _) = run_melee(&mut run, |_| turned);
    let Fire::Melee { blow, .. } = fires[0].1 else {
        panic!("a blow");
    };
    assert!(blow.origin.unwrap().position.distance(want) < 1e-5);

    let mut s = series();
    s.blasts[0].attachment = "Fist".into();
    let table = blast(BlastKind::Shoot, "Fire");
    let mut run =
        ShootRun::start(&process(), Some(&s), Some(&table), draw(1, true), &ctx()).unwrap();
    let out = run_series(&mut run, 5.0, |_| turned);
    let Fire::Shoot { aim, .. } = out.fires[0].1 else {
        panic!("a projectile");
    };
    assert!(aim.origin.unwrap().position.distance(want) < 1e-5);
}

#[test]
fn a_blast_whose_attachment_the_model_lacks_lands_nothing_but_unposed_models_keep_the_stand_in() {
    let at = |places| {
        clips(
            vec![clip(
                "Swing",
                1.0,
                vec![blast_at(BlastKind::Melee, "Blast", 0.4, places)],
            )],
            &["Swing"],
            &[],
            0.2,
        )
    };
    let mut sw = swing();
    sw.blasts[0].attachment = "Fist".into();
    let land = |table: &_, ctx: ExecContext| {
        let mut rng = Seq(vec![0.5], 0);
        let mut run = MeleeRun::start(&attack(), Some(&sw), Some(table), &mut rng, &ctx).unwrap();
        run_melee(&mut run, |_| ctx).0
    };
    // The model has attachments, not the blast's: nothing, however close the foe is.
    let other = at(vec![placed("Elbow", Vec3::ZERO)]);
    assert!(land(&other, ctx()).is_empty());
    // The model's attachments are not known: the stand-in measure (3 m blast, foe at 2 m).
    let unknown = at(vec![]);
    assert_eq!(land(&unknown, ctx()).len(), 1);
    // The stand-in counts the foe's body radius, not a metre: 3 m blast, eye 3.5 m away.
    let body = Some(crate::enemy_bullets::PlayerBody {
        feet: Vec3::ZERO,
        radius: 0.4,
        height: 2.0,
    });
    let far = ExecContext {
        foe_distance: Some(3.5),
        foe_body: body,
        ..ctx()
    };
    assert!(land(&unknown, far).is_empty());
    let near = ExecContext {
        foe_distance: Some(3.3),
        ..far
    };
    assert_eq!(land(&unknown, near).len(), 1);
}

#[test]
fn a_series_forces_its_mover_from_the_order_to_the_end_and_a_stopped_puppet_stays_stopped() {
    use crate::movers::MoverKind;
    let mut s = series();
    s.forced_mover = Some(ss2_format_cb::Mover {
        class: "CMCDontMove".into(),
        kind: ss2_format_cb::MoverKind::DontMove,
        speed_multiplier: 1.0,
        look_at_foe: true,
        moving_period_override: None,
        auto_off_time: -1.0,
        auto_off_distance: 0.0,
    });
    // The puppet may walk (the draw says it does not stop): the forced mover steers it.
    let mut run = start_series(s.clone(), 2, false);
    let mut forced_ticks = 0;
    let mut last = None;
    for _ in 0..600 {
        let step = run.advance(DT, &ctx());
        if step.forced_mover == Some(MoverKind::DontMove) {
            forced_ticks += 1;
        }
        last = Some(step);
        if last.as_ref().unwrap().done {
            break;
        }
    }
    let last = last.unwrap();
    assert!(
        last.done && last.forced_mover.is_none(),
        "released at the end"
    );
    assert!(
        forced_ticks > 40,
        "forced for the whole series: {forced_ticks}"
    );
    // Without a mover record nothing is forced.
    let mut run = start_series(series(), 1, false);
    assert_eq!(run.advance(DT, &ctx()).forced_mover, None);
    // T09-020b: a puppet on a tactic keeps the tactic's mover (`PrepareForCGS`).
    let held = ExecContext {
        mover_held: true,
        ..ctx()
    };
    let mut run = ShootRun::start(
        &process(),
        Some(&s),
        Some(&shot_clips()),
        draw(2, false),
        &held,
    )
    .unwrap();
    assert_eq!(run.advance(DT, &held).forced_mover, None);
}

/// T09-246: a process of the primary fire key spends a shot of the puppet's primary count at each shot it starts, and
/// with none left it fires nothing more and ends (the empty click is the caller's); the secondary key's count is
/// its own and a count below 0 (`None`) is no limit.
#[test]
fn a_series_spends_the_puppets_shots_and_ends_when_none_are_left() {
    let mut s = series();
    s.player_fire = 1;
    // Three shots left of five.
    let with = |ammo| ExecContext { ammo, ..ctx() };
    let mut run = start_series(s.clone(), 5, true);
    let mut spent = AmmoUse::default();
    let mut fires = 0;
    let mut ended = false;
    for _ in 0..(20.0 / DT) as usize {
        let step = run.advance(DT, &with([Some(3 - spent.spent[0]), None]));
        fires += step.fires.len();
        spent.add(run.take_ammo_use());
        if step.done {
            ended = true;
            break;
        }
    }
    assert!(ended);
    assert_eq!(fires, 3);
    assert_eq!(spent.spent, [3, 0]);
    assert!(spent.dry, "the fourth shot clicks");
    // No limit: all five, nothing spent, no click.
    let mut run = start_series(s.clone(), 5, true);
    let out = run_series(&mut run, 20.0, |_| with([None, Some(0)]));
    assert_eq!(out.fires.len(), 5);
    assert_eq!(run.take_ammo_use(), AmmoUse::default());
    // A process of the secondary key reads the secondary count.
    s.player_fire = 2;
    let mut run = start_series(s.clone(), 2, true);
    let out = run_series(&mut run, 20.0, |_| with([Some(0), Some(9)]));
    assert_eq!(out.fires.len(), 2);
    assert_eq!(run.take_ammo_use().spent, [0, 2]);
    // A process of no key spends none, even with the counts at 0.
    s.player_fire = 0;
    let mut run = start_series(s, 2, true);
    let out = run_series(&mut run, 20.0, |_| with([Some(0), Some(0)]));
    assert_eq!(out.fires.len(), 2);
    assert_eq!(run.take_ammo_use(), AmmoUse::default());
}

/// T09-823: a series that lobs raises the puppet's aim by the throw's pitch from the pose on, the shot carries it,
/// and the look comes down before the series ends.
#[test]
fn a_lobbing_series_raises_the_aim_while_it_prepares() {
    let lob = ProjectileClass {
        falls_under_gravity: true,
        ..projectile(40.0)
    };
    let mut s = series();
    s.adjust_pitch = true;
    s.skip_look_pause = false;
    s.wait_before = 0.5;
    s.blasts = vec![ShootBlast::new("Blast", Some(lob), None)];
    let mut run = start_series(s.clone(), 1, true);
    let raised = std::f32::consts::FRAC_PI_4;
    assert!(
        (run.added_pitch() - raised).abs() < 1e-6,
        "no graph: 45 degrees"
    );
    let out = run_series(&mut run, 5.0, |_| ctx());
    let Some((_, Fire::Shoot { aim, .. })) = out.fires.first() else {
        panic!("{:?}", out.fires);
    };
    assert!((aim.pitch - raised).abs() < 1e-6);
    assert_eq!(run.added_pitch(), 0.0);
    // T09-868: a look that turns at a quarter turn a second takes half a second to go up, and as long to come down.
    let looking = ExecContext {
        look_speed: std::f32::consts::FRAC_PI_2,
        ..ctx()
    };
    let first = out.fires[0].0;
    let mut run = ShootRun::start(
        &process(),
        Some(&s),
        Some(&shot_clips()),
        draw(1, true),
        &looking,
    )
    .unwrap();
    let slow = run_series(&mut run, 5.0, |_| looking);
    assert!(near(slow.fires[0].0, first + 0.5), "{:?}", slow.fires);
    assert!(
        near(slow.end.unwrap(), out.end.unwrap() + 1.0),
        "{:?}",
        slow.end
    );
    // Without the process's flag, or with a blast that flies straight, the aim stays.
    s.adjust_pitch = false;
    assert_eq!(start_series(s.clone(), 1, true).added_pitch(), 0.0);
    s.adjust_pitch = true;
    s.blasts = series().blasts;
    assert_eq!(start_series(s, 1, true).added_pitch(), 0.0);
}
