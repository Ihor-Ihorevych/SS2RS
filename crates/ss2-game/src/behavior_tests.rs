use std::collections::BTreeMap;

use ss2_format_cb::{
    Action, ActionKind as CbAction, ActionList, Band as CbBand, CharacterBehavior, Graph,
    Moment as CbMoment, MomentHandler as CbHandler, Mover, MoverKind as CbMover, ShootAction,
    State as CbState, Term, TermKind as CbTerm, VelocityAdjuster,
};
use ss2_vfs::{EntryKind, Vfs, VfsPath};

use super::*;
use crate::action_select::Moment;
use crate::brain;

// ---- hand-built behaviours ------------------------------------------------------------------------

pub(crate) fn action(kind: CbAction, weight: f32) -> Action {
    Action {
        weight,
        term: None,
        weight_over_health: None,
        weight_over_distance: None,
        weight_over_area: None,
        kind,
    }
}

pub(crate) fn handler(moment: CbMoment, actions: Vec<Action>) -> CbHandler {
    CbHandler {
        lists: vec![ActionList { moment, actions }],
    }
}

pub(crate) fn shoot(id: &str) -> CbAction {
    CbAction::Shoot(Box::new(ShootAction {
        id: id.into(),
        min_shoots: 1,
        max_shoots: 1,
        while_moving_over_distance: None,
        while_moving_over_area: None,
        count_over_distance: None,
        count_over_area: None,
    }))
}

pub(crate) fn mover(kind: CbMover) -> Mover {
    Mover {
        class: "CMCTest".into(),
        kind,
        speed_multiplier: 1.0,
        look_at_foe: true,
        moving_period_override: None,
        auto_off_time: -1.0,
        auto_off_distance: -1.0,
    }
}

pub(crate) fn band(
    name: &str,
    distance: f32,
    mover: Option<Mover>,
    period: f32,
    handler: CbHandler,
) -> CbBand {
    CbBand {
        name: name.into(),
        distance,
        mover,
        period: Some(Graph::Constant(period)),
        period_randomize: 0.25,
        handler,
        velocity: VelocityAdjuster::default(),
    }
}

pub(crate) fn state(name: &str, land: Vec<CbBand>) -> CbState {
    CbState {
        name: name.into(),
        land,
        air: Vec::new(),
        water: Vec::new(),
        handler: CbHandler::default(),
    }
}

/// Kleer-shaped: behaviour-wide `Chainballs`, state `Default` with `Slash` (3, melee), `Middle`
/// (70, towards the foe, "do nothing" or "pass on") and `Far` (500), and a second state.
pub(crate) fn sample_behavior() -> CharacterBehavior {
    CharacterBehavior {
        name: "Sample".into(),
        alignment: 1,
        active_range: 250.0,
        sense_range: 10.0,
        threat_range: 10.0,
        initial_reaction_period: -1.0,
        auto_change_foe_chance: 0.0,
        think_period_override: None,
        altitude_min: None,
        altitude_max: None,
        handler: handler(CbMoment::Action, vec![action(shoot("Chainballs"), 1.0)]),
        states: vec![
            state(
                "Default",
                vec![
                    band(
                        "Slash",
                        3.0,
                        None,
                        0.0,
                        handler(
                            CbMoment::Action,
                            vec![action(CbAction::Melee { id: "Slash".into() }, 1.0)],
                        ),
                    ),
                    band(
                        "Middle",
                        70.0,
                        Some(mover(CbMover::TowardsFoe)),
                        3.0,
                        handler(
                            CbMoment::Action,
                            vec![
                                action(CbAction::NoAction, 1.0),
                                action(CbAction::PassOn, 1.0),
                            ],
                        ),
                    ),
                    band(
                        "Far",
                        500.0,
                        Some(mover(CbMover::TowardsFoe)),
                        3.0,
                        handler(CbMoment::Action, vec![action(CbAction::NoAction, 1.0)]),
                    ),
                ],
            ),
            state(
                "Shooter",
                vec![band(
                    "Middle",
                    150.0,
                    Some(mover(CbMover::DontMove)),
                    1.0,
                    handler(CbMoment::Action, vec![action(CbAction::PassOn, 4.0)]),
                )],
            ),
        ],
    }
}

#[test]
fn a_behavior_compiles_into_band_lists_and_handlers() {
    let def = CompiledBehavior::compile(&sample_behavior()).unwrap();
    assert_eq!(def.name, "Sample");
    assert_eq!(def.states.len(), 2);
    let default = &def.states[0];
    let lookup = default.lookup(Medium::Land);
    assert_eq!(lookup.len(), 3);
    assert!(lookup.windows(2).all(|w| w[0].distance < w[1].distance));
    // `Middle` of both states is one area (identifier compared, not the band).
    assert_eq!(
        default.bands(Medium::Land)[1].id,
        def.states[1].bands(Medium::Land)[0].id
    );
    assert_eq!(def.area_name(lookup[0].id), Some("Slash"));
    // The melee action got a table slot; do-nothing and pass-on need none.
    assert_eq!(def.action_count(), 2, "Chainballs and Slash");
    let middle = &default.bands(Medium::Land)[1].handler.lists[0];
    assert_eq!(middle.moment, Moment::Action);
    assert_eq!(middle.actions.len(), 2);
    assert_eq!(middle.actions[1].weight, 1.0);
    // The band's timing carries the real graph and randomiser.
    let timing = &default.bands(Medium::Land)[1].timing;
    assert_eq!(timing.period, Some(ValueGraph::Constant(3.0)));
    assert_eq!(timing.randomize, 0.25);
    assert_eq!(def.state_index("Shooter"), Some(1));
    assert_eq!(def.initial_state(Some("Shooter")), 1);
    assert_eq!(def.initial_state(Some("Nope")), 0, "falls back to Default");
    assert_eq!(def.initial_state(None), 0);
}

#[test]
fn a_state_keeps_one_band_list_per_medium() {
    let mut cb = sample_behavior();
    cb.states[1].air = std::mem::take(&mut cb.states[1].land);
    let def = CompiledBehavior::compile(&cb).unwrap();
    assert!(def.states[1].bands(Medium::Land).is_empty());
    assert_eq!(def.states[1].lookup(Medium::Air).len(), 1);
    assert_eq!(def.alignment, 1);
}

#[test]
fn terms_and_graphs_convert_and_unsupported_ones_refuse_the_file() {
    let mut cb = sample_behavior();
    let health = Term {
        not_true: true,
        kind: CbTerm::Health {
            observation: 4,
            value: 20,
            accumulative: false,
        },
    };
    let mut a = action(CbAction::PassOn, 1.0);
    a.term = Some(health);
    a.weight_over_area = Some(Graph::Linear {
        x_scale: 2.0,
        y_scale: 3.0,
        points: vec![(0.0, 0.0), (2.0, 1.0)],
    });
    cb.handler = handler(CbMoment::Damage, vec![a.clone()]);
    let def = CompiledBehavior::compile(&cb).unwrap();
    let entry = &def.handler.lists[0].actions[0];
    let term = entry.term.as_ref().unwrap();
    assert!(term.not_true);
    assert!(matches!(
        term.kind,
        TermKind::Health {
            mode: HealthMode::DroppedEvery,
            value: 20,
            accumulative: false
        }
    ));
    // Both scales folded in: x / 2, y * 3.
    assert_eq!(
        entry.over_area,
        Some(ValueGraph::Points(vec![(0.0, 0.0), (1.0, 3.0)]))
    );

    a.term = Some(Term {
        not_true: false,
        kind: CbTerm::WarMeasure {
            measure: 3,
            past_period: 5.0,
        },
    });
    cb.handler = handler(CbMoment::Damage, vec![a.clone()]);
    let def = CompiledBehavior::compile(&cb).unwrap();
    assert!(matches!(
        def.handler.lists[0].actions[0].term.as_ref().unwrap().kind,
        TermKind::WarMeasure {
            measure: 3,
            past_period
        } if past_period == 5.0
    ));
    a.term = None;
    a.weight_over_health = Some(Graph::Other {
        class: "CSineGraph".into(),
        scale: 1.0,
        points: vec![],
    });
    cb.handler = handler(CbMoment::Damage, vec![a]);
    assert!(CompiledBehavior::compile(&cb).is_err(), "sine weight graph");
}

#[test]
fn movers_map_onto_the_movement_catalogue() {
    let band_with = |kind: CbMover| {
        let mut b = band("B", 10.0, Some(mover(kind)), 1.0, CbHandler::default());
        b.velocity.speed = 1.5;
        let mut cb = sample_behavior();
        cb.states[0].land = vec![b];
        let def = CompiledBehavior::compile(&cb).unwrap();
        def.states[0].bands(Medium::Land)[0].clone()
    };
    let circle = |initial_direction| CbMover::CircleAroundFoe {
        inner_range: 8.0,
        outer_range: 16.0,
        change_direction_time_min: 2.0,
        change_direction_time_max: 5.0,
        initial_direction,
    };
    assert_eq!(
        band_with(circle(1)).mover_kind(0.9),
        MoverKind::CircleAroundFoe {
            circle_right: false
        }
    );
    assert_eq!(
        band_with(circle(2)).mover_kind(0.1),
        MoverKind::CircleAroundFoe { circle_right: true }
    );
    assert_eq!(
        band_with(circle(0)).mover_kind(0.7),
        MoverKind::CircleAroundFoe { circle_right: true }
    );
    // T09-064: the circling mover's turn times travel with the band; a time of 0 means never.
    assert_eq!(band_with(circle(0)).circle_flip(), Some((2.0, 5.0)));
    assert_eq!(band_with(CbMover::DontMove).circle_flip(), None);
    assert_eq!(
        band_with(CbMover::CircleAroundFoe {
            inner_range: 8.0,
            outer_range: 16.0,
            change_direction_time_min: 0.0,
            change_direction_time_max: 0.0,
            initial_direction: 0,
        })
        .circle_flip(),
        None
    );
    assert_eq!(
        band_with(CbMover::DontMove).mover_kind(0.0),
        MoverKind::DontMove
    );
    assert_eq!(
        band_with(CbMover::AwayFromFoe).mover_kind(0.0),
        MoverKind::AwayFromFoe
    );
    let pattern = CbMover::PatternMoving {
        period: 3.0,
        period_max: 6.0,
        h_angle_min: Some(Graph::Other {
            class: "CSineGraph".into(),
            scale: -80.0,
            points: vec![(0.0, 0.0), (1.0, 1.0)],
        }),
        h_angle_max: None,
        multiplier: None,
    };
    assert_eq!(
        band_with(pattern).mover_kind(0.0),
        MoverKind::PatternMoving {
            period_min: 3.0,
            period_max: 6.0,
            angle_min: crate::movers::WeaveGraph::new(
                "CSineGraph",
                &[(0.0, 0.0), (1.0, 1.0)],
                1.0,
                -80.0
            ),
            angle_max: None,
            multiplier: None,
            from: None,
        }
    );
    // The mover's own speed multiplier times the band's velocity adjuster.
    let b = band_with(CbMover::TowardsFoe);
    assert_eq!(b.speed_factor(), 1.5);
    // No mover: towards the foe.
    let mut cb = sample_behavior();
    cb.states[0].land[0].mover = None;
    let def = CompiledBehavior::compile(&cb).unwrap();
    assert_eq!(
        def.states[0].bands(Medium::Land)[0].mover_kind(0.3),
        MoverKind::TowardsFoe
    );
}

// ---- the real install -----------------------------------------------------------------------------

pub(crate) fn all_cb_files(vfs: &dyn Vfs) -> Vec<VfsPath> {
    let mut stack = vec![VfsPath::root()];
    let mut out = Vec::new();
    while let Some(d) = stack.pop() {
        for e in vfs.list(&d).unwrap() {
            let path = d.join(&e.name).unwrap();
            if e.kind == EntryKind::Dir {
                stack.push(path);
            } else if path.extension() == Some("cb") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

/// The three classes T09-063 executed (the refused counts "before" T09-086).
fn executed_before_t09_086(kind: &ss2_format_cb::ActionKind) -> bool {
    matches!(
        kind,
        ss2_format_cb::ActionKind::Melee { .. }
            | ss2_format_cb::ActionKind::Shoot(_)
            | ss2_format_cb::ActionKind::ChangeState { .. }
    )
}

/// Data-gated: every `.cb` file of the install compiles, its bands are ascending, and the action
/// classes split into the ones the game layer executes and the ones it still refuses. Prints the
/// refused counts before (T09-063: three classes) and after (T09-086). Skips without
/// `SS2_DATA_DIR`.
#[test]
fn every_real_behavior_compiles_and_the_executable_classes_are_counted() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let paths = all_cb_files(&vfs);
    assert_eq!(paths.len(), 82);
    let mut executable: BTreeMap<String, usize> = BTreeMap::new();
    let mut refused_after: BTreeMap<String, usize> = BTreeMap::new();
    let mut refused_before: BTreeMap<String, usize> = BTreeMap::new();
    let mut failures = Vec::new();
    for path in &paths {
        match load(&vfs, path.as_str()) {
            Ok(def) => {
                for i in 0..def.action_count() {
                    let kind = def.action(i as u32).unwrap();
                    let class = kind.class_name().to_string();
                    if !executed_before_t09_086(kind) {
                        *refused_before.entry(class.clone()).or_default() += 1;
                    }
                    let map = if brain::is_executable(kind) {
                        &mut executable
                    } else {
                        &mut refused_after
                    };
                    *map.entry(class).or_default() += 1;
                }
                for s in &def.states {
                    for m in Medium::ALL {
                        let l = s.lookup(m);
                        assert!(l.windows(2).all(|w| w[0].distance < w[1].distance));
                    }
                }
            }
            Err(e) => failures.push(e),
        }
    }
    let total = |m: &BTreeMap<String, usize>| m.values().sum::<usize>();
    eprintln!(
        "executed classes {executable:?}
refused before T09-086 ({}): {refused_before:?}
refused after ({}): {refused_after:?}",
        total(&refused_before),
        total(&refused_after)
    );
    assert!(failures.is_empty(), "{failures:?}");
    assert!(executable.contains_key("SBAShoot"));
    assert!(executable.contains_key("SBAMelee"));
    assert!(executable.contains_key("SBAAnimation"));
    assert!(executable.contains_key("SBAList"));
    // No shipped class is refused any more.
    assert!(refused_after.is_empty(), "{refused_after:?}");
}

/// Data-gated: Kleer's two states, as `ai.md` describes them.
#[test]
fn kleer_compiles_to_the_spec_s_bands() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let def = load(
        &vfs,
        "content/serioussam2/databases/behaviors/enemies/kleer.cb",
    )
    .unwrap();
    let default = &def.states[def.state_index("Default").unwrap()];
    let names: Vec<_> = default
        .bands(Medium::Land)
        .iter()
        .map(|b| (b.name.as_str(), b.distance))
        .collect();
    assert_eq!(
        names,
        [
            ("Slash", 3.0),
            ("Jump", 6.0),
            ("Close", 25.0),
            ("Middle", 70.0),
            ("Far", 500.0)
        ]
    );
    // Slash: no mover (towards the foe), a period of 0 s.
    let slash = &default.bands(Medium::Land)[0];
    assert_eq!(slash.mover_kind(0.0), MoverKind::TowardsFoe);
    assert_eq!(slash.timing.period, Some(ValueGraph::Constant(0.0)));
    // Middle: "do nothing" and "pass on", 3 s.
    let middle = &default.bands(Medium::Land)[3];
    assert_eq!(middle.handler.lists[0].actions.len(), 2);
    // Behaviour-wide `Action`: the Chainballs shot.
    assert_eq!(
        def.handler
            .lists
            .iter()
            .filter(|l| l.moment == Moment::Action)
            .count(),
        1
    );
}
