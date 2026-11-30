use super::*;

/// Replays a fixed list of draws, then panics (a test that draws more than it scripted is wrong).
struct Script(Vec<f32>, usize);

impl Script {
    fn new(draws: &[f32]) -> Self {
        Self(draws.to_vec(), 0)
    }
}

impl UnitRng for Script {
    fn next_unit(&mut self) -> f32 {
        let v = self.0[self.1];
        self.1 += 1;
        v
    }
}

/// Always `r` for both draws of a moment.
fn both(r: f32) -> Script {
    Script::new(&[r, r])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    Shoot,
    Melee,
}

fn act(a: Act, w: f32) -> ActionEntry<Act> {
    ActionEntry::new(ActionKind::Act(a), w)
}

fn handler(actions: Vec<ActionEntry<Act>>) -> MomentHandler<Act> {
    MomentHandler::single(Moment::Action, actions)
}

fn only_band<'a>(h: &'a MomentHandler<Act>) -> Handlers<'a, Act> {
    Handlers {
        band: Some(h),
        ..Handlers::default()
    }
}

fn run<'a>(
    handlers: Handlers<'a, Act>,
    sit: &Situation,
    rng: &mut dyn UnitRng,
) -> Handled<'a, Act> {
    handle_moment(handlers, Moment::Action, sit, rng, &mut |_| true)
}

fn foe_situation() -> Situation {
    Situation {
        has_foe: true,
        foe_is_player: true,
        area: Some(1),
        area_ratio: 0.5,
        distance_ratio: 0.5,
        ..Situation::default()
    }
}

// ---- the list selection (spec test vectors) ------------------------------------------------------

#[test]
fn a_failed_term_drops_the_action_and_the_survivor_takes_every_draw() {
    let term = ValidityTerm::new(TermKind::HasTool("Gun".into()));
    let h = handler(vec![
        act(Act::Shoot, 1.0),
        act(Act::Melee, 3.0).with_term(term),
    ]);
    for r in [0.0, 0.5, 0.999] {
        let out = run(only_band(&h), &foe_situation(), &mut both(r));
        assert_eq!(out.outcome, Outcome::Action(&Act::Shoot), "r = {r}");
        assert_eq!(out.level, Some(HandlerLevel::Band));
    }
}

#[test]
fn the_running_share_test_is_strictly_greater_than_the_draw() {
    let mut sit = foe_situation();
    sit.tools.push("Gun".into());
    let term = ValidityTerm::new(TermKind::HasTool("Gun".into()));
    let h = handler(vec![
        act(Act::Shoot, 1.0),
        act(Act::Melee, 3.0).with_term(term),
    ]);
    // Shares 0.25 and 1.0.
    let pick = |r| run(only_band(&h), &sit, &mut both(r)).outcome;
    assert_eq!(pick(0.1), Outcome::Action(&Act::Shoot));
    assert_eq!(pick(0.249), Outcome::Action(&Act::Shoot));
    assert_eq!(
        pick(0.25),
        Outcome::Action(&Act::Melee),
        "exactly 0.25 is not below 0.25"
    );
    assert_eq!(pick(0.9), Outcome::Action(&Act::Melee));
}

#[test]
fn pass_on_moves_to_the_next_level_and_no_action_stops_the_search() {
    let band = handler(vec![
        ActionEntry::new(ActionKind::NoAction, 1.0),
        ActionEntry::new(ActionKind::PassOn, 1.0),
    ]);
    let behaviour = handler(vec![act(Act::Shoot, 1.0)]);
    let handlers = Handlers {
        band: Some(&band),
        behaviour: Some(&behaviour),
        ..Handlers::default()
    };
    let sit = foe_situation();
    let out = run(handlers, &sit, &mut both(0.3));
    assert_eq!(out.outcome, Outcome::NoAction);
    assert_eq!(out.level, Some(HandlerLevel::Band));
    assert!(out.started(), "doing nothing still counts as handled");
    let out = run(handlers, &sit, &mut both(0.7));
    assert_eq!(out.outcome, Outcome::Action(&Act::Shoot));
    assert_eq!(out.level, Some(HandlerLevel::Behaviour));
}

#[test]
fn a_refused_action_ends_its_list_without_a_second_draw_and_the_next_level_is_tried() {
    let band = handler(vec![act(Act::Melee, 1.0), act(Act::Shoot, 1.0)]);
    let behaviour = handler(vec![act(Act::Shoot, 1.0)]);
    let handlers = Handlers {
        band: Some(&band),
        behaviour: Some(&behaviour),
        ..Handlers::default()
    };
    let mut calls = Vec::new();
    let out = handle_moment(
        handlers,
        Moment::Action,
        &foe_situation(),
        &mut both(0.1),
        &mut |a| {
            calls.push(*a);
            false
        },
    );
    assert_eq!(out.outcome, Outcome::Nothing);
    assert!(!out.started());
    // Melee was drawn and refused: the band list's other entry is not tried (no second draw), but
    // the refusal counts as "nothing started" so the behaviour-wide list gets its turn.
    assert_eq!(calls, vec![Act::Melee, Act::Shoot]);
}

#[test]
fn an_empty_matching_list_or_all_zero_weights_end_the_selection_at_once() {
    let empty = MomentHandler::<Act>::single(Moment::Action, vec![]);
    let zero = handler(vec![act(Act::Melee, 0.0), act(Act::Shoot, -2.0)]);
    let later = handler(vec![act(Act::Shoot, 1.0)]);
    // Two lists for the same moment in one handler (not in the data): the second is never tried
    // after a matching list that yields nothing.
    let mut doubled = empty.clone();
    doubled.lists.extend(later.lists.clone());
    for h in [&empty, &zero, &doubled] {
        let out = run(only_band(h), &foe_situation(), &mut both(0.5));
        assert_eq!(out.outcome, Outcome::Nothing);
    }
}

#[test]
fn a_list_for_another_moment_is_skipped_and_a_later_matching_list_is_used() {
    let h = MomentHandler {
        lists: vec![
            ActionList {
                moment: Moment::Idle,
                actions: vec![act(Act::Melee, 1.0)],
            },
            ActionList {
                moment: Moment::Action,
                actions: vec![act(Act::Shoot, 1.0)],
            },
        ],
    };
    let out = run(only_band(&h), &foe_situation(), &mut both(0.5));
    assert_eq!(out.outcome, Outcome::Action(&Act::Shoot));
}

#[test]
fn weight_graphs_multiply_and_clamp_at_zero() {
    let mut a = act(Act::Melee, 2.0);
    a.over_health = Some(ValueGraph::Points(vec![(0.0, 0.0), (1.0, 1.0)]));
    a.over_area = Some(ValueGraph::Constant(-5.0)); // negative: the weight clamps to 0
    let b = act(Act::Shoot, 1.0);
    let h = handler(vec![a.clone(), b.clone()]);
    let mut sit = foe_situation();
    sit.health_ratio = 0.5;
    assert_eq!(
        run(only_band(&h), &sit, &mut both(0.0)).outcome,
        Outcome::Action(&Act::Shoot),
        "a clamped weight leaves only the other action"
    );
    // Without the negative graph: 2 * 0.5 = 1 against 1: even odds.
    a.over_area = None;
    let h = handler(vec![a, b]);
    let pick = |r| run(only_band(&h), &sit, &mut both(r)).outcome;
    assert_eq!(pick(0.49), Outcome::Action(&Act::Melee));
    assert_eq!(pick(0.51), Outcome::Action(&Act::Shoot));
}

// ---- levels and draws -------------------------------------------------------------------------------

#[test]
fn levels_are_tried_instance_band_state_behaviour_and_the_first_start_wins() {
    let instance = handler(vec![ActionEntry::new(ActionKind::PassOn, 1.0)]);
    let band = handler(vec![ActionEntry::new(ActionKind::PassOn, 1.0)]);
    let state = handler(vec![act(Act::Melee, 1.0)]);
    let behaviour = handler(vec![act(Act::Shoot, 1.0)]);
    let all = Handlers {
        instance: Some(&instance),
        band: Some(&band),
        state: Some(&state),
        behaviour: Some(&behaviour),
    };
    let out = run(all, &foe_situation(), &mut both(0.5));
    assert_eq!(out.outcome, Outcome::Action(&Act::Melee));
    assert_eq!(
        out.level,
        Some(HandlerLevel::State),
        "band passed on, state started"
    );

    let instance = handler(vec![act(Act::Shoot, 1.0)]);
    let out = run(
        Handlers {
            instance: Some(&instance),
            ..all
        },
        &foe_situation(),
        &mut both(0.5),
    );
    assert_eq!(out.level, Some(HandlerLevel::Instance));
}

#[test]
fn the_instance_handler_uses_the_first_draw_and_the_levels_a_second_fresh_one() {
    // Instance: Shoot 1 / Melee 1; first draw 0.9 picks Melee but the puppet refuses it, so the
    // search goes on with a fresh draw 0.1 on the band list (Shoot 1 / Melee 1) -> Shoot.
    let instance = handler(vec![act(Act::Shoot, 1.0), act(Act::Melee, 1.0)]);
    let band = handler(vec![act(Act::Shoot, 1.0), act(Act::Melee, 1.0)]);
    let handlers = Handlers {
        instance: Some(&instance),
        band: Some(&band),
        ..Handlers::default()
    };
    let mut seen = Vec::new();
    let mut rng = Script::new(&[0.9, 0.1]);
    let out = handle_moment(
        handlers,
        Moment::Action,
        &foe_situation(),
        &mut rng,
        &mut |a| {
            seen.push(*a);
            *a == Act::Shoot
        },
    );
    assert_eq!(seen, vec![Act::Melee, Act::Shoot]);
    assert_eq!(out.outcome, Outcome::Action(&Act::Shoot));
    assert_eq!(out.level, Some(HandlerLevel::Band));
    assert_eq!(rng.1, 2, "exactly two draws per moment");
}

#[test]
fn nothing_when_no_level_has_a_list() {
    let out = run(Handlers::default(), &foe_situation(), &mut both(0.5));
    assert_eq!(out.outcome, Outcome::Nothing);
    assert_eq!(out.level, None);
}

/// The spec's worked example (Kleer, foe 50 m away): band `Middle` = [No action 1, Pass on 1],
/// behaviour-wide `Action` = [Shoot 1].
#[test]
fn kleer_middle_band_shoots_about_half_the_think_points() {
    let band = handler(vec![
        ActionEntry::new(ActionKind::NoAction, 1.0),
        ActionEntry::new(ActionKind::PassOn, 1.0),
    ]);
    let behaviour = handler(vec![act(Act::Shoot, 1.0)]);
    let handlers = Handlers {
        band: Some(&band),
        behaviour: Some(&behaviour),
        ..Handlers::default()
    };
    let sit = foe_situation();
    let mut rng = ActionRng::for_key(7);
    let n = 20_000;
    let shots = (0..n)
        .filter(|_| matches!(run(handlers, &sit, &mut rng).outcome, Outcome::Action(_)))
        .count();
    let share = shots as f32 / n as f32;
    assert!((share - 0.5).abs() < 0.02, "shot share {share}");
}

// ---- distribution -----------------------------------------------------------------------------------

#[test]
fn weights_set_the_probabilities_with_a_fixed_seed() {
    let h = handler(vec![act(Act::Shoot, 1.0), act(Act::Melee, 3.0)]);
    let sit = foe_situation();
    let mut rng = ActionRng::for_key(42);
    let n = 40_000;
    let melee = (0..n)
        .filter(|_| run(only_band(&h), &sit, &mut rng).outcome == Outcome::Action(&Act::Melee))
        .count();
    let share = melee as f32 / n as f32;
    assert!((share - 0.75).abs() < 0.01, "melee share {share}");
}

#[test]
fn the_same_seed_gives_the_same_choices_and_other_seeds_differ() {
    let h = handler(vec![act(Act::Shoot, 1.0), act(Act::Melee, 1.0)]);
    let sit = foe_situation();
    let trace = |key: u64| {
        let mut rng = ActionRng::for_key(key);
        (0..64)
            .map(|_| run(only_band(&h), &sit, &mut rng).outcome == Outcome::Action(&Act::Melee))
            .collect::<Vec<_>>()
    };
    assert_eq!(trace(5), trace(5));
    assert_ne!(trace(5), trace(6));
}

#[test]
fn draws_stay_in_the_half_open_unit_interval() {
    let mut rng = ActionRng::for_key(0);
    for _ in 0..100_000 {
        let r = rng.next_unit();
        assert!((0.0..1.0).contains(&r), "{r}");
    }
}

// ---- validity terms -----------------------------------------------------------------------------------

fn health_sit(h: i32, d: i32, nominal: i32) -> Situation {
    Situation {
        health: HealthRecord {
            health: h,
            nominal,
            last_damage: d,
            ..HealthRecord::default()
        },
        ..foe_situation()
    }
}

fn health(mode: HealthMode, value: i32, accumulative: bool) -> ValidityTerm {
    ValidityTerm::new(TermKind::Health {
        mode,
        value,
        accumulative,
    })
}

#[test]
fn health_mode_4_counts_whole_steps_lost_from_the_nominal_health() {
    let t = health(HealthMode::DroppedEvery, 20, false);
    assert!(t.holds(&health_sit(75, 10, 100)), "85 -> 75");
    assert!(!t.holds(&health_sit(75, 4, 100)), "79 -> 75");
    assert!(
        !t.holds(&health_sit(70, 30, 100)),
        "the first hit from full health never triggers"
    );
    assert!(t.holds(&health_sit(55, 15, 100)), "70 -> 55");
}

#[test]
fn health_mode_2_needs_the_hit_to_be_this_instant() {
    let t = health(HealthMode::DroppedBelow, 50, false);
    let mut s = health_sit(40, 20, 100);
    s.health.hit_this_instant = true;
    assert!(t.holds(&s));
    s.health.hit_this_instant = false;
    assert!(!t.holds(&s), "one step later");
    let mut s = health_sit(55, 5, 100);
    s.health.hit_this_instant = true;
    assert!(!t.holds(&s), "60 -> 55 does not get below 50");
}

#[test]
fn health_mode_5_is_a_multiple_crossed_downward() {
    let t = health(HealthMode::HealedEvery, 20, false);
    assert!(t.holds(&health_sit(15, 10, 100)), "25 -> 15");
    assert!(!t.holds(&health_sit(25, 10, 100)), "35 -> 25");
}

#[test]
fn health_modes_0_1_3_and_the_accumulating_form() {
    assert!(health(HealthMode::Below, 10, false).holds(&health_sit(9, 0, 100)));
    assert!(!health(HealthMode::Below, 10, false).holds(&health_sit(10, 0, 100)));
    assert!(health(HealthMode::Above, 10, false).holds(&health_sit(11, 0, 100)));
    assert!(health(HealthMode::HealedAbove, 10, false).holds(&health_sit(20, 5, 100)));
    let acc = health(HealthMode::DroppedEvery, 50, true);
    let mut s = health_sit(40, 30, 100);
    s.health.accumulated = 60;
    assert!(acc.holds(&s));
    s.health.accumulated = 30;
    assert!(!acc.holds(&s));
}

#[test]
fn a_zero_step_never_divides() {
    assert!(!health(HealthMode::DroppedEvery, 0, false).holds(&health_sit(50, 10, 100)));
    assert!(!health(HealthMode::HealedEvery, 0, false).holds(&health_sit(50, 10, 100)));
}

#[test]
fn foe_angle_matches_the_spec_vectors() {
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    let (h, p) = foe_angle(0.0, 0.0, Vec3::new(0.0, 0.0, -10.0));
    assert!(near(h, 0.0) && near(p, 0.0), "straight ahead: {h} {p}");
    let (h, _) = foe_angle(0.0, 0.0, Vec3::new(-10.0, 0.0, 0.0));
    assert!(near(h, 90.0), "left of a puppet facing -Z is positive: {h}");
    let (h, _) = foe_angle(0.0, 0.0, Vec3::new(10.0, 0.0, 0.0));
    assert!(near(h, -90.0), "{h}");
    let (h, _) = foe_angle(0.0, 0.0, Vec3::new(0.0, 0.0, 10.0));
    assert!(near(h.abs(), 180.0), "behind: {h}");
    let (_, p) = foe_angle(0.0, 0.0, Vec3::new(0.0, 5.0, -8.66));
    assert!(near(p, 30.0), "{p}");
    let (h, _) = foe_angle(std::f32::consts::FRAC_PI_2, 0.0, Vec3::new(0.0, 0.0, -10.0));
    assert!(near(h, -90.0), "puppet heading 90: {h}");
    let (h, p) = foe_angle(0.0, 0.0, Vec3::ZERO);
    assert!(near(h, -180.0) && near(p, 0.0), "zero direction: {h} {p}");
}

#[test]
fn foe_angle_term_is_inclusive_and_false_without_a_foe() {
    let t = ValidityTerm::new(TermKind::FoeAngle {
        heading_min: -45.0,
        heading_max: 45.0,
        pitch_min: -90.0,
        pitch_max: 90.0,
    });
    let mut s = foe_situation();
    s.foe_angle = Some((45.0, 0.0));
    assert!(t.holds(&s));
    s.foe_angle = Some((45.1, 0.0));
    assert!(!t.holds(&s));
    s.foe_angle = Some((0.0, 0.0));
    s.has_foe = false;
    assert!(!t.holds(&s));
    assert!(t.clone().negated().holds(&s), "the evaluator negates");
}

#[test]
fn simple_terms() {
    let mut s = foe_situation();
    s.state_duration = 10.5;
    assert!(ValidityTerm::new(TermKind::CurrentStateDuration(10.0)).holds(&s));
    assert!(!ValidityTerm::new(TermKind::CurrentStateDuration(10.5)).holds(&s));
    assert!(ValidityTerm::new(TermKind::FoeIsPlayer).holds(&s));
    assert!(!ValidityTerm::new(TermKind::FoeIsPlayer).negated().holds(&s));
    s.closest_player_distance = Some(8.0);
    assert!(ValidityTerm::new(TermKind::PlayerDistance(8.0)).holds(&s));
    assert!(!ValidityTerm::new(TermKind::PlayerDistance(7.9)).holds(&s));
    assert!(ValidityTerm::new(TermKind::CurrentArea(1)).holds(&s));
    assert!(!ValidityTerm::new(TermKind::CurrentArea(2)).holds(&s));
    assert!(ValidityTerm::new(TermKind::HasFoe).holds(&s));
    assert!(!ValidityTerm::new(TermKind::HasFoeCandidate).holds(&s));
    s.foe_in_knock_out = true;
    assert!(ValidityTerm::new(TermKind::KnockOut).holds(&s));
    s.foe_melee_hit = true;
    assert!(ValidityTerm::new(TermKind::MeleeSuccess).holds(&s));
    assert!(!ValidityTerm::new(TermKind::HasTool("Gun".into())).holds(&s));
}

#[test]
fn the_combiner_evaluates_both_sub_terms_and_nests_negation() {
    let a = ValidityTerm::new(TermKind::HasFoe); // true
    let b = ValidityTerm::new(TermKind::HasFoeCandidate); // false
    let combo = |op, a: ValidityTerm, b: ValidityTerm| {
        ValidityTerm::new(TermKind::Combiner {
            a: Some(Box::new(a)),
            b: Some(Box::new(b)),
            op,
        })
    };
    let s = foe_situation();
    assert!(!combo(CombineOp::And, a.clone(), b.clone()).holds(&s));
    assert!(combo(CombineOp::Or, a.clone(), b.clone()).holds(&s));
    // A negated combiner of AND(true, false): the combiner is false, the list sees true.
    assert!(
        combo(CombineOp::And, a.clone(), b.clone())
            .negated()
            .holds(&s)
    );
    // Sub-terms are negated by their own flag first: AND(true, not false) holds.
    assert!(combo(CombineOp::And, a.clone(), b.clone().negated()).holds(&s));
    // A missing sub-term is false, and the combiner's own flag still applies afterwards.
    let missing = ValidityTerm::new(TermKind::Combiner {
        a: Some(Box::new(a)),
        b: None,
        op: CombineOp::Or,
    });
    assert!(!missing.holds(&s));
    assert!(missing.negated().holds(&s));
}

#[test]
fn a_term_in_a_list_can_make_it_pick_nothing() {
    let h = handler(vec![act(Act::Melee, 1.0).with_term(health(
        HealthMode::Below,
        10,
        false,
    ))]);
    let out = run(only_band(&h), &health_sit(50, 0, 100), &mut both(0.5));
    assert_eq!(out.outcome, Outcome::Nothing);
}

// ---- the think period -----------------------------------------------------------------------------------

#[test]
fn think_period_matches_the_spec_vectors() {
    let timing = BandTiming {
        period: Some(ValueGraph::Constant(3.0)),
        randomize: 0.25,
    };
    // k = 0.4 * 0.25 = 0.1, factor 1.2.
    let normal = think_period(Some(&timing), 0.5, 0.9, 1.0, 0.3);
    assert!((normal - 3.6).abs() < 1e-5, "{normal}");
    let serious = think_period(Some(&timing), 0.5, 0.9, 1.75, 0.3);
    assert!((serious - 3.6 / 1.75).abs() < 1e-5, "{serious}");
    // No band: 1 + u, no multiplier at all.
    assert!((think_period(None, -1.0, 0.9, 1.75, 0.25) - 1.25).abs() < 1e-6);
    // A band without a graph keeps 1 + u but still applies the factor.
    let no_graph = BandTiming {
        period: None,
        randomize: 0.0,
    };
    assert!((think_period(Some(&no_graph), 0.5, 0.2, 1.0, 0.5) - 1.5).abs() < 1e-6);
}

#[test]
fn think_delay_counts_from_the_last_action_and_never_drops_below_the_floor() {
    assert!((think_delay(10.0, 3.0, 11.0) - 2.0).abs() < 1e-6);
    assert_eq!(think_delay(10.0, 3.0, 14.0), MIN_THINK_DELAY, "already due");
    // A band with period 0 thinks at the engine's fastest rate.
    let zero = BandTiming {
        period: Some(ValueGraph::Constant(0.0)),
        randomize: 0.25,
    };
    let x = think_period(Some(&zero), 0.5, 0.7, 1.0, 0.5);
    assert_eq!(think_delay(5.0, x, 5.0), MIN_THINK_DELAY);
}

#[test]
fn value_graph_interpolates_and_holds_flat_beyond_its_ends() {
    let g = ValueGraph::Points(vec![(0.0, 1.0), (1.0, 3.0)]);
    assert_eq!(g.value(-1.0), 1.0);
    assert_eq!(g.value(0.5), 2.0);
    assert_eq!(g.value(2.0), 3.0);
    assert_eq!(ValueGraph::Points(vec![]).value(0.3), 0.0);
}

// ---- the war measure (T09-079) ---------------------------------------------------------------------

#[test]
fn the_war_ring_keeps_sixty_one_second_samples_and_answers_the_maximum_lately() {
    // `behavior-validity-terms.md` test vector: five puppets fight from t = 10 s to 20 s;
    // at t = 25 the last 5 samples (t = 20 to 24) hold 0 and the last 30 hold 5.
    let mut ring = WarRing::default();
    for second in 1..=25 {
        ring.push(if (10..20).contains(&second) { 5 } else { 0 });
    }
    assert_eq!(ring.max_lately(5.0), 0);
    assert_eq!(ring.max_lately(30.0), 5);
    // The period is truncated and clamped to 1..=60.
    assert_eq!(ring.max_lately(0.2), 0, "the newest sample alone");
    assert_eq!(ring.max_lately(500.0), 5);
    assert_eq!(ring.max_lately(f32::NAN), 0);
    // The oldest sample is overwritten after 60.
    for _ in 0..60 {
        ring.push(1);
    }
    assert_eq!(ring.max_lately(60.0), 1);
}

#[test]
fn the_war_measure_term_compares_with_the_history() {
    let mut s = foe_situation();
    s.war.push(3);
    s.war.push(7);
    let term = |measure| {
        ValidityTerm::new(TermKind::WarMeasure {
            measure,
            past_period: 2.0,
        })
    };
    assert!(term(7).holds(&s), "<= the maximum of the last two");
    assert!(!term(8).holds(&s));
    assert!(term(8).negated().holds(&s));
    let one_second = ValidityTerm::new(TermKind::WarMeasure {
        measure: 7,
        past_period: 1.0,
    });
    assert!(one_second.holds(&s), "the newest sample is 7");
    s.war.push(0);
    assert!(!one_second.holds(&s));
    assert!(term(7).holds(&s), "7 is still within the last two samples");
}
