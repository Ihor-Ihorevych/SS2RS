use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_format_cb::{ActionKind as CbAction, Moment as CbMoment};
use ss2_physics::query::QueryWorld;
use ss2_sim::{Record, RecordValue, Transform};

use super::*;
use crate::action_select::ActionRng;
use crate::ai::{AiProfile, AttackKind};
use crate::behavior::CompiledBehavior;
use crate::behavior::tests::{action, handler, sample_behavior, shoot};
use crate::entities::GameplayWorld;
use crate::projectile::{DamageType, Pair};

fn projectile() -> ProjectileClass {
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
        flying_speed: 50.0,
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

fn tables() -> AttackTables {
    AttackTables {
        melee: vec![(
            "Slash".into(),
            MeleeAttack {
                range: 3.0,
                damage: 15.0,
            },
        )],
        shoot: vec![(
            "Chainballs".into(),
            ShootAttack {
                start_distance: -1.0,
                wait_before: 0.0,
                aim_time: 0.0,
                wait_after: 0.0,
                blast_count: 2,
                projectile: Some(projectile()),
                bullets: None,
            },
        )],
        ..AttackTables::default()
    }
}

fn brain_of(cb: &ss2_format_cb::CharacterBehavior) -> PuppetBrain {
    PuppetBrain {
        def: Arc::new(CompiledBehavior::compile(cb).unwrap()),
        attacks: tables(),
    }
}

fn sample_brain() -> PuppetBrain {
    brain_of(&sample_behavior())
}

fn ctx(horizontal: f32, reach: Option<f32>) -> ExecContext {
    ExecContext {
        horizontal_distance: Some(horizontal),
        reach_distance: reach,
        foe_visible: reach.is_some(),
        foe_distance: reach,
        melee_slack: 1.0,
        ..ExecContext::default()
    }
}

/// The action table index of the first action of the given class.
fn index_of(brain: &PuppetBrain, class: &str) -> u32 {
    (0..brain.def.action_count() as u32)
        .find(|&i| brain.def.action(i).unwrap().class_name() == class)
        .unwrap()
}

#[test]
fn the_plan_walks_the_real_bands_of_the_current_state() {
    let brain = sample_brain();
    let at = |d: Option<f32>, state: u16| plan(&brain, state, d, 8.0, 1.0, 0.9, Medium::Land);
    let slash = at(Some(2.0), 0);
    let m = slash.matched.unwrap();
    assert_eq!(brain.def.area_name(m.id), Some("Slash"));
    assert_eq!((m.start, m.end), (0.0, 3.0));
    assert_eq!(
        slash.mover,
        MoverKind::TowardsFoe,
        "no mover: towards the foe"
    );
    // "The next band starts at the previous one's distance"; equal belongs to the next band.
    let middle = at(Some(3.0), 0);
    assert_eq!(
        brain.def.area_name(middle.matched.unwrap().id),
        Some("Middle")
    );
    assert!((middle.distance_ratio - 3.0 / 250.0).abs() < 1e-6);
    assert_eq!(middle.engagement.chase_speed, 8.0);
    assert!(middle.engagement.engage_range.is_infinite());
    // Beyond the last band, and without a foe: no band, towards the foe.
    for p in [at(Some(600.0), 0), at(None, 0)] {
        assert!(p.matched.is_none());
        assert_eq!(p.distance_ratio, -1.0);
        assert_eq!(p.mover, MoverKind::TowardsFoe);
        assert!(p.timing.is_none());
    }
    // The other state's own list.
    let shooter = at(Some(100.0), 1);
    assert_eq!(shooter.mover, MoverKind::DontMove);
    assert!(
        at(Some(200.0), 1).matched.is_none(),
        "past that state's 150"
    );
}

#[test]
fn the_next_band_distance_of_the_last_band_is_the_active_range() {
    let brain = sample_brain();
    let at = |d: f32| {
        let p = plan(&brain, 0, Some(d), 8.0, 1.0, 0.9, Medium::Land);
        p.matched.unwrap().next
    };
    assert_eq!(at(2.0), Some(70.0), "`Slash`: the next band is `Middle`");
    assert_eq!(at(100.0), Some(250.0), "`Far` is last: the active range");
}

#[test]
fn the_handlers_are_band_state_and_behavior_wide() {
    let brain = sample_brain();
    let p = plan(&brain, 0, Some(2.0), 8.0, 1.0, 0.0, Medium::Land);
    let h = handlers(&brain, 0, &p);
    assert!(h.instance.is_none());
    assert!(h.band.is_some());
    assert!(h.state.is_some());
    assert!(h.behaviour.is_some());
    let none = plan(&brain, 0, None, 8.0, 1.0, 0.0, Medium::Land);
    assert!(handlers(&brain, 0, &none).band.is_none());
}

#[test]
fn actions_resolve_to_the_puppets_attack_records_by_id() {
    let brain = sample_brain();
    let melee = index_of(&brain, "SBAMelee");
    let shot = index_of(&brain, "SBAShoot");
    assert!(matches!(resolve_action(&brain, melee), Resolved::Melee(m) if m.damage == 15.0));
    assert!(matches!(resolve_action(&brain, shot), Resolved::Shoot(s) if s.blast_count == 2));
    // An id the puppet's own file does not have fails; so does a bad index.
    let empty = PuppetBrain {
        attacks: AttackTables::default(),
        ..brain.clone()
    };
    assert_eq!(resolve_action(&empty, melee), Resolved::Missing);
    assert_eq!(resolve_action(&empty, shot), Resolved::Missing);
    assert_eq!(resolve_action(&brain, 999), Resolved::Missing);
    assert!(is_executable(brain.def.action(melee).unwrap()));
}

#[test]
fn melee_and_shoot_start_as_latent_behaviours_and_need_a_visible_foe() {
    use crate::action_run::ActionRunner;
    use crate::action_select::Situation;
    let brain = sample_brain();
    let melee = index_of(&brain, "SBAMelee");
    let shot = index_of(&brain, "SBAShoot");
    let situation = Situation::default();
    // `execute` answers the state change only: a swing and a series of shots are the runner's.
    assert_eq!(execute(&brain, melee, &ctx(2.0, Some(2.0))), None);
    assert_eq!(execute(&brain, shot, &ctx(2.0, Some(2.0))), None);
    for (index, name) in [(melee, "melee"), (shot, "shot")] {
        let mut runner = ActionRunner::for_key(1);
        assert_eq!(
            execute_in(&brain, index, &ctx(2.0, Some(2.0)), &mut runner, &situation),
            Some(Executed::Handled),
            "{name}"
        );
        assert!(runner.is_busy(), "{name} is latent");
        assert!(
            runner.take_started().is_empty(),
            "{name}: nothing hurts at the moment it starts"
        );
        // `CanSeeFoe`: refused when the foe cannot be seen (reach is `None` in this helper).
        let mut runner = ActionRunner::for_key(1);
        assert_eq!(
            execute_in(&brain, index, &ctx(2.0, None), &mut runner, &situation),
            None,
            "{name}: foe not visible"
        );
        assert!(!runner.is_busy());
    }
}

#[test]
fn a_state_change_resolves_by_name_and_the_leap_is_refused() {
    let mut cb = sample_behavior();
    cb.handler = handler(
        CbMoment::Action,
        vec![
            action(
                CbAction::ChangeState {
                    state: "Shooter".into(),
                },
                1.0,
            ),
            action(
                CbAction::ChangeState {
                    state: "Nowhere".into(),
                },
                1.0,
            ),
            action(
                CbAction::Animation {
                    id: "Wound".into(),
                    move_during: false,
                },
                1.0,
            ),
            action(
                CbAction::Unknown {
                    class: "SBASomethingElse".into(),
                },
                1.0,
            ),
        ],
    );
    let brain = brain_of(&cb);
    let ids: Vec<u32> = (0..brain.def.action_count() as u32).collect();
    let results: Vec<_> = ids.iter().map(|&i| resolve_action(&brain, i)).collect();
    assert!(results.contains(&Resolved::ChangeState(1)));
    assert!(
        results.contains(&Resolved::Missing),
        "an unknown state fails"
    );
    assert!(
        results.contains(&Resolved::Runner),
        "an animation goes to the puppet's action runner (T09-086)"
    );
    assert!(results.contains(&Resolved::Unsupported("SBASomethingElse")));
    for &i in &ids {
        if matches!(
            resolve_action(&brain, i),
            Resolved::Unsupported(_) | Resolved::Missing | Resolved::Runner
        ) {
            assert_eq!(execute(&brain, i, &ctx(1.0, Some(1.0))), None);
        }
    }
    assert!(is_executable(brain.def.action(ids[2]).unwrap()));
    assert!(
        !is_executable(brain.def.action(ids[3]).unwrap()),
        "an unknown class"
    );
}

#[test]
fn the_next_think_follows_the_band_period() {
    let brain = sample_brain();
    let mut rng = ActionRng::for_key(1);
    // `Middle`: graph 3.0, randomiser 0.25, puppet rnd 0.9 -> 3.0 * (1 + 2 * 0.4 * 0.25) = 3.6.
    let p = plan(&brain, 0, Some(30.0), 8.0, 1.0, 0.9, Medium::Land);
    let d = next_think(&p, 0.5, 0.9, 1.0, &mut rng);
    assert!((d - 3.6).abs() < 1e-5, "{d}");
    // `Slash`: period 0 -> the engine's fastest rate.
    let p = plan(&brain, 0, Some(2.0), 8.0, 1.0, 0.9, Medium::Land);
    assert_eq!(
        next_think(&p, 0.5, 0.9, 1.0, &mut rng),
        crate::action_select::MIN_THINK_DELAY
    );
    // No band: 1 + u seconds, u a fresh draw.
    let p = plan(&brain, 0, Some(900.0), 8.0, 1.0, 0.9, Medium::Land);
    let d = next_think(&p, -1.0, 0.9, 1.0, &mut rng);
    assert!((1.0..2.0).contains(&d), "{d}");
}

#[test]
fn a_change_of_band_times_the_pending_think_again() {
    let brain = sample_brain();
    let mut rng = ActionRng::for_key(1);
    let at = |d| plan(&brain, 0, Some(d), 8.0, 1.0, 0.5, Medium::Land);
    let mut ai = AiState::default();
    // Thinking in `Middle` (period 3), one second ago.
    retime_think(&mut ai, &at(30.0), 0, false, || {
        next_think(&at(30.0), 0.5, 0.5, 1.0, &mut rng)
    });
    ai.start_think(3.0);
    ai.attack_cooldown -= 1.0;
    retime_think(&mut ai, &at(31.0), 0, false, || {
        next_think(&at(31.0), 0.5, 0.5, 1.0, &mut rng)
    });
    assert_eq!(ai.attack_cooldown, 2.0, "same band: nothing is timed again");
    // Into `Slash`, which thinks as fast as the engine can.
    retime_think(&mut ai, &at(2.0), 0, false, || {
        next_think(&at(2.0), 0.5, 0.5, 1.0, &mut rng)
    });
    assert_eq!(ai.attack_cooldown, 0.0);
    // Back out, with a think pending: its period, less the time already waited.
    ai.start_think(1.5);
    ai.attack_cooldown -= 1.0;
    retime_think(&mut ai, &at(30.0), 0, false, || {
        next_think(&at(30.0), 0.5, 0.5, 1.0, &mut rng)
    });
    assert!((ai.attack_cooldown - 2.0).abs() < 1e-5, "{ai:?}");
    // While a generic behaviour runs there is no think point to move.
    retime_think(&mut ai, &at(2.0), 0, true, || {
        next_think(&at(2.0), 0.5, 0.5, 1.0, &mut rng)
    });
    assert!((ai.attack_cooldown - 2.0).abs() < 1e-5, "{ai:?}");
}

// ---- through `think_ai` ----------------------------------------------------------------------------

fn puppet_record(id: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
    .member(
        "SPuppetEntity",
        "en_pcbCharacterBehavior",
        RecordValue::File("content/test/kleer.cb".into()),
    )
    .member(
        "SPuppetEntity",
        "en_idDefaultState",
        RecordValue::Text("Shooter".into()),
    )
}

fn world_with(brain: PuppetBrain) -> (GameplayWorld, ss2_sim::EntityId) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(7)]);
    let id = report.entities[0].1.unwrap();
    let puppet = world.puppet_mut(id).unwrap();
    puppet.position = Vec3::ZERO;
    puppet.attack = Some(crate::enemy_attacks::EnemyAttackProfile {
        chase_speed: 0.0,
        melee: Some(MeleeAttack {
            range: 3.0,
            damage: 15.0,
        }),
        shoot: None,
        knockout: None,
    });
    puppet.brain = Some(brain);
    (world, id)
}

fn run(world: &mut GameplayWorld, foe: Vec3, seconds: f32) -> Vec<AttackKind> {
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let mut out = Vec::new();
    let steps = (seconds * 60.0) as usize;
    for _ in 0..steps {
        out.extend(
            world
                .think_ai(&physics, &[foe], &profile, 1.0 / 60.0)
                .into_iter()
                .map(|a| a.kind),
        );
    }
    out
}

#[test]
fn the_placed_record_s_behavior_and_state_are_read() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_record(7)]);
    let puppet = world.puppet(report.entities[0].1.unwrap()).unwrap();
    assert_eq!(
        puppet.behavior_path.as_deref(),
        Some("content/test/kleer.cb")
    );
    assert_eq!(puppet.default_state.as_deref(), Some("Shooter"));
    assert!(puppet.brain.is_none(), "not attached until resolved");
}

#[test]
fn a_puppet_in_the_melee_band_swings_at_the_band_s_pace() {
    let (mut world, id) = world_with(sample_brain());
    world.puppet_mut(id).unwrap().blackboard.state = 0;
    // 2 m: the `Slash` band (period 0): one blow at once, then the shared 1 s swing duration.
    let events = run(&mut world, Vec3::new(2.0, 0.0, 0.0), 3.5);
    assert!(
        events
            .iter()
            .all(|e| *e == AttackKind::Melee { damage: 15.0 }),
        "{events:?}"
    );
    assert!((3..=5).contains(&events.len()), "{}", events.len());
}

#[test]
fn the_wide_shot_is_only_a_coin_flip_in_the_middle_band() {
    // `Middle` lists "do nothing" and "pass on" at equal weights: half of the think points end
    // there, half fall through to the behaviour-wide `Chainballs` shot (Kleer's own shape).
    let (mut world, id) = world_with(sample_brain());
    world.puppet_mut(id).unwrap().blackboard.state = 0;
    let events = run(&mut world, Vec3::new(30.0, 0.0, 0.0), 300.0);
    let shots = events
        .iter()
        .filter(|e| matches!(e, AttackKind::Shoot { blast_count: 1, .. }))
        .count()
        / 2;
    // One series of the two-blast process is two blasts (T09-087).
    assert_eq!(shots * 2, events.len(), "nothing but shots at 30 m");
    // 3.6 s between think points (period 3 s, puppet factor): about 80 think points in 300 s.
    assert!((15..=65).contains(&shots), "{shots} shots in 300 s");
    // Deterministic.
    let (mut again, id) = world_with(sample_brain());
    again.puppet_mut(id).unwrap().blackboard.state = 0;
    let second = run(&mut again, Vec3::new(30.0, 0.0, 0.0), 300.0);
    assert_eq!(events, second);
}

/// T09-059's point: a dual-capable enemy shoots while it is still approaching, because the
/// behaviour-wide shot is tried at every think point of the walking band, not only once the puppet
/// stands in its melee range.
#[test]
fn a_puppet_shoots_while_still_walking_towards_its_foe() {
    let (mut world, id) = world_with(sample_brain());
    world.puppet_mut(id).unwrap().blackboard.state = 0;
    world
        .puppet_mut(id)
        .unwrap()
        .attack
        .as_mut()
        .unwrap()
        .chase_speed = 2.0;
    let physics = QueryWorld::new();
    let profile = AiProfile::default();
    let foe = [Vec3::new(60.0, 0.0, 0.0)];
    let mut shots_while_far = 0;
    for _ in 0..(60 * 30) {
        let events = world.think_ai(&physics, &foe, &profile, 1.0 / 60.0);
        let distance = (foe[0] - world.puppet(id).unwrap().position).length();
        shots_while_far += events
            .iter()
            .filter(|e| matches!(e.kind, AttackKind::Shoot { .. }) && distance > 10.0)
            .count();
    }
    let moved = world.puppet(id).unwrap().position.x;
    assert!(moved > 20.0, "it walked {moved} m towards the foe");
    assert!(
        shots_while_far >= 1,
        "shots while approaching: {shots_while_far}"
    );
}

#[test]
fn a_state_change_action_moves_the_puppet_to_the_named_state() {
    let mut cb = sample_behavior();
    // Both bands of `Default` now switch state; nothing else is listed.
    cb.states[0].land[1].handler = handler(
        CbMoment::Action,
        vec![action(
            CbAction::ChangeState {
                state: "Shooter".into(),
            },
            1.0,
        )],
    );
    let (mut world, id) = world_with(brain_of(&cb));
    assert_eq!(world.puppet(id).unwrap().blackboard.state, 0);
    let events = run(&mut world, Vec3::new(30.0, 0.0, 0.0), 1.0);
    assert!(events.is_empty(), "a state change fires no attack");
    // `SetDesiredState`: the state changes at the next move update
    // (T09-079: `crate::ai_moments`).
    assert_eq!(world.puppet(id).unwrap().blackboard.state, 1);
}

#[test]
fn a_refused_action_fires_nothing_and_the_puppet_thinks_again_later() {
    let mut cb = sample_behavior();
    cb.states[0].land[1].handler = handler(
        CbMoment::Action,
        vec![action(CbAction::LeapOntoFoe { id: "Jump".into() }, 1.0)],
    );
    cb.handler = handler(CbMoment::Action, vec![action(shoot("Missing"), 1.0)]);
    let (mut world, id) = world_with(brain_of(&cb));
    let events = run(&mut world, Vec3::new(30.0, 0.0, 0.0), 30.0);
    assert!(events.is_empty());
    assert!(world.puppet(id).unwrap().alive);
}

/// The attacks of a puppet at the origin whose behaviour leaps at a player 8 m ahead, with another
/// puppet at `other` (if any).
fn leap_attacks(other: Option<Vec3>) -> (Vec<crate::ai::AttackEvent>, Option<ss2_sim::EntityId>) {
    leap_attacks_past(other, None)
}

/// [`leap_attacks`], the other puppet's hull `radius` metres wide (if given).
fn leap_attacks_past(
    other: Option<Vec3>,
    radius: Option<f32>,
) -> (Vec<crate::ai::AttackEvent>, Option<ss2_sim::EntityId>) {
    let mut cb = sample_behavior();
    let leap = || vec![action(CbAction::LeapOntoFoe { id: "Jump".into() }, 1.0)];
    for land in &mut cb.states[0].land {
        land.handler = handler(CbMoment::Action, leap());
    }
    cb.handler = handler(CbMoment::Action, leap());
    let mut brain = brain_of(&cb);
    brain.attacks.leaps.push((
        "Jump".into(),
        crate::charge::LeapRecord {
            animation: "empty".into(),
            forward: 2.0,
            up: 0.5,
            damage: 20.0,
            damage_type: DamageType::Punch,
            kick_impulse: 0.0,
            launch_heading: 0.0,
            launch_pitch: 0.0,
            run_away: 0.5,
            wait_after: 0.0,
            rotate: false,
            after_animation: String::new(),
            after_probability: 0.0,
        },
    ));
    let (mut world, id) = world_with(brain);
    if let Some(attack) = &mut world.puppet_mut(id).unwrap().attack {
        attack.chase_speed = 6.0;
    }
    let other = other.map(|at| {
        let report = world.spawn_records(&[puppet_record(8)]);
        let other = report.entities[0].1.unwrap();
        let puppet = world.puppet_mut(other).unwrap();
        puppet.position = at;
        puppet.passive = true;
        puppet.hull.radius = radius.unwrap_or(puppet.hull.radius);
        other
    });
    let corners = [
        Vec3::new(-40.0, 0.0, -40.0),
        Vec3::new(-40.0, 0.0, 40.0),
        Vec3::new(40.0, 0.0, 40.0),
        Vec3::new(40.0, 0.0, -40.0),
    ];
    let floor = ss2_physics::spatial::TriMesh::new(&corners, &[0, 1, 2, 0, 2, 3]).unwrap();
    let mut physics = QueryWorld::new();
    physics
        .set_static(floor, vec![Default::default(); 2])
        .unwrap();
    let player = Vec3::new(0.0, 0.0, -8.0);
    world.set_player_hull(0, crate::player_hull::PlayerHull::standing(player));
    let profile = AiProfile::default();
    let mut out = Vec::new();
    for _ in 0..240 {
        out.extend(world.think_ai(&physics, &[player + Vec3::Y * 1.6], &profile, 1.0 / 60.0));
        if !out.is_empty() {
            break;
        }
    }
    (out, other)
}

/// T09-884: a leap that meets another puppet on its way hits that one, not the player it leapt at.
#[test]
fn a_leap_lands_on_the_puppet_in_its_way() {
    use crate::ai::AttackGeometry;
    use crate::foe::Foe;
    let whom = |attacks: &[crate::ai::AttackEvent]| match attacks {
        [
            crate::ai::AttackEvent {
                kind: AttackKind::Melee { damage },
                geometry: AttackGeometry::Touch { by, .. },
                ..
            },
        ] => (*by, *damage),
        other => panic!("one touch: {other:?}"),
    };
    let (attacks, _) = leap_attacks(None);
    assert_eq!(whom(&attacks), (Foe::Player(0), 20.0));
    let (attacks, other) = leap_attacks(Some(Vec3::new(0.0, 0.0, -3.0)));
    assert_eq!(whom(&attacks), (Foe::Puppet(other.unwrap()), 20.0));
    // One beside its way is not hit.
    let (attacks, _) = leap_attacks(Some(Vec3::new(2.5, 0.0, -3.0)));
    assert_eq!(whom(&attacks), (Foe::Player(0), 20.0));
    // T09-910: nor is a boss whose hull is its whole model (129 m of radius for Kwongo): everybody in his arena
    // stands inside it.
    let (attacks, _) = leap_attacks_past(Some(Vec3::new(0.0, 0.0, -60.0)), Some(129.0));
    assert_eq!(whom(&attacks), (Foe::Player(0), 20.0));
}
