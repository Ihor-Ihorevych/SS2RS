use std::collections::BTreeMap;

use ss2_format_ep::{ParamMember, ParamObject, ParamValue};
use ss2_vfs::{EntryKind, Vfs, VfsPath};

use super::*;
use crate::read::read_behavior;

// ---- hand-built trees --------------------------------------------------------------------------

fn m(owner: &str, name: &str, value: ParamValue) -> ParamMember {
    ParamMember {
        owner: owner.into(),
        name: name.into(),
        value,
    }
}

fn obj(class: &str, members: Vec<ParamMember>) -> ParamValue {
    ParamValue::Object(Box::new(ParamObject {
        class: class.into(),
        members,
    }))
}

fn flt(v: f64) -> ParamValue {
    ParamValue::Float(v)
}

fn ident(s: &str) -> ParamValue {
    ParamValue::Ident(s.into())
}

fn int(v: i64) -> ParamValue {
    ParamValue::Int(v)
}

fn value_graph(y: f64) -> ParamValue {
    obj(
        "CValueGraph",
        vec![
            m("CGraph", "7", flt(1.0)),
            m("CGraph", "8", flt(1.0)),
            m(
                "CValueGraph",
                "1",
                obj(
                    "CControlPoint",
                    vec![
                        m(
                            "CControlPoint",
                            "3",
                            obj(
                                "Vector2f",
                                vec![m("Vector2f", "1", flt(0.0)), m("Vector2f", "2", flt(y))],
                            ),
                        ),
                        m("CControlPoint", "4", int(0)),
                    ],
                ),
            ),
        ],
    )
}

fn action_base(weight: f64, term: ParamValue) -> Vec<ParamMember> {
    vec![
        m("CBehaviorAction", "ba_pcValidityTerm", term),
        m("CBehaviorAction", "ba_fWeight", flt(weight)),
        m(
            "CBehaviorAction",
            "ba_pgrWeightOverHealthMultiplier",
            ParamValue::Null,
        ),
        m(
            "CBehaviorAction",
            "ba_pgrWeightOverDistanceMultiplier",
            ParamValue::Null,
        ),
        m(
            "CBehaviorAction",
            "ba_pgrWeightOverAreaRatioMultiplier",
            ParamValue::Null,
        ),
    ]
}

fn plain(class: &str, weight: f64) -> ParamValue {
    obj(class, action_base(weight, ParamValue::Null))
}

fn melee(id: &str, weight: f64, term: ParamValue) -> ParamValue {
    let mut v = action_base(weight, term);
    v.push(m("SBAMelee", "mel_idMeleeAttack", ident(id)));
    obj("SBAMelee", v)
}

fn handler(lists: Vec<(&str, Vec<ParamValue>)>) -> ParamValue {
    obj(
        "CAIMomentHandler",
        vec![m(
            "CAIMomentHandler",
            "caimh_amhMomentHandlers",
            ParamValue::List(
                lists
                    .into_iter()
                    .map(|(moment, actions)| {
                        obj(
                            "CBehaviorActionList",
                            vec![
                                m("CBehaviorActionList", "bal_idMoment", ident(moment)),
                                m(
                                    "CBehaviorActionList",
                                    "bal_abaActions",
                                    ParamValue::List(actions),
                                ),
                            ],
                        )
                    })
                    .collect(),
            ),
        )],
    )
}

fn band(name: &str, distance: f64, mover: ParamValue, h: ParamValue) -> ParamValue {
    obj(
        "CCustomBehaviorArea",
        vec![
            m("CCustomBehaviorArea", "cba_idArea", ident(name)),
            m("CCustomBehaviorArea", "cba_fDistance", flt(distance)),
            m("CCustomBehaviorArea", "cba_pmcMoveCharacter", mover),
            m(
                "CCustomBehaviorArea",
                "cba_pgrActionFrequencyOverAreaRatio",
                value_graph(3.0),
            ),
            m(
                "CCustomBehaviorArea",
                "cba_fActionPeriodRandomizeMultiplier",
                flt(0.25),
            ),
            m("CCustomBehaviorArea", "cba_mhAIMomentHandler", h),
            m(
                "CCustomBehaviorArea",
                "cba_avaVelocityAdjuster",
                obj(
                    "SAreaVelocityAdjuster",
                    vec![
                        m(
                            "SAreaVelocityAdjuster",
                            "ava_fAccelerationMultiplier",
                            flt(1.0),
                        ),
                        m(
                            "SAreaVelocityAdjuster",
                            "ava_fDeccelerationMultiplier",
                            flt(1.0),
                        ),
                        m("SAreaVelocityAdjuster", "ava_fSpeedMultiplier", flt(1.5)),
                        m(
                            "SAreaVelocityAdjuster",
                            "ava_fMovingRotationMultiplier",
                            flt(1.0),
                        ),
                        m(
                            "SAreaVelocityAdjuster",
                            "ava_fStandingRotationMultiplier",
                            flt(1.0),
                        ),
                    ],
                ),
            ),
        ],
    )
}

fn mover(class: &str) -> ParamValue {
    obj(
        class,
        vec![
            m("SMoveCharacter", "mc_fSpeedMultiplier", flt(1.0)),
            m("SMoveCharacter", "mc_bLookAtFoe", int(1)),
            m(
                "SMoveCharacter",
                "mc_pgrMovingPeriodOverride",
                ParamValue::Null,
            ),
            m("SMoveCharacter", "mc_fAutoOffTime", flt(-1.0)),
            m("SMoveCharacter", "mc_fAutoOffDistance", flt(-1.0)),
        ],
    )
}

fn state(name: &str, land: Vec<ParamValue>) -> ParamValue {
    let areas = |v: Vec<ParamValue>| {
        obj(
            "CDipContentAreas",
            vec![m(
                "CDipContentAreas",
                "dca_ccbaCustomBehaviorAreas",
                ParamValue::List(v),
            )],
        )
    };
    obj(
        "CCharacterState",
        vec![
            m("CCharacterState", "cs_idState", ident(name)),
            m("CCharacterState", "cs_dcLand", areas(land)),
            m("CCharacterState", "cs_dcAir", areas(vec![])),
            m("CCharacterState", "cs_dcWater", areas(vec![])),
            m("CCharacterState", "cs_mhAIMomentHandler", handler(vec![])),
        ],
    )
}

fn behavior_root(states: Vec<ParamValue>, wide: ParamValue, based_on: ParamValue) -> ParamObject {
    ParamObject {
        class: "CCharacterBehavior".into(),
        members: vec![
            m("CCharacterBehavior", "cb_idName", ident("Test")),
            m("CCharacterBehavior", "cb_pcbBasedOnCharacter", based_on),
            m(
                "CCharacterBehavior",
                "cb_fadFoeAsigningDescriptor",
                obj(
                    "CFoeAsigingDescriptor",
                    vec![m(
                        "CFoeAsigingDescriptor",
                        "fad_fAutoChangeFoeChance",
                        flt(2.0),
                    )],
                ),
            ),
            m("CCharacterBehavior", "cb_baAligment", int(1)),
            m("CCharacterBehavior", "cb_fActiveRange", flt(250.0)),
            m("CCharacterBehavior", "cb_fSenseRange", flt(10.0)),
            m("CCharacterBehavior", "cb_fThreatRange", flt(10.0)),
            m(
                "CCharacterBehavior",
                "cb_acsCharacterStates",
                ParamValue::List(states),
            ),
            m("CCharacterBehavior", "cb_fInitialReactionPeriod", flt(-1.0)),
            m(
                "CCharacterBehavior",
                "cb_pgrThinkPeriodOveride",
                ParamValue::Null,
            ),
            m("CCharacterBehavior", "cb_pgrAltitudeMin", ParamValue::Null),
            m("CCharacterBehavior", "cb_pgrAltitudeMax", ParamValue::Null),
            m("CCharacterBehavior", "gdc_ahActionHandler", wide),
        ],
    }
}

fn sample() -> ParamObject {
    let slash = band(
        "Slash",
        3.0,
        ParamValue::Null,
        handler(vec![(
            "Action",
            vec![melee("Slash", 1.0, ParamValue::Null)],
        )]),
    );
    let close = band(
        "Close",
        25.0,
        mover("CMCTowardsFoe"),
        handler(vec![(
            "Action",
            vec![plain("CBANoAction", 1.0), plain("CBADefaultAction", 3.0)],
        )]),
    );
    let term = obj(
        "SBAVTHealth",
        vec![
            m("CBAValidityTerm", "vt_bNotTrue", int(1)),
            m("SBAVTHealth", "vth_hoObservation", int(4)),
            m("SBAVTHealth", "vth_slValue", int(20)),
            m("SBAVTHealth", "vth_bAccumulative", int(0)),
        ],
    );
    behavior_root(
        vec![state("Default", vec![slash, close])],
        handler(vec![
            ("Action", vec![plain("SBAMystery", 2.0)]),
            ("Damage", vec![melee("Hit", 1.0, term)]),
        ]),
        ParamValue::Null,
    )
}

#[test]
fn a_hand_built_behavior_maps_onto_the_typed_model() {
    let cb = read_behavior(&sample()).unwrap();
    assert_eq!(cb.name, "Test");
    assert_eq!(cb.alignment, 1);
    assert_eq!(cb.active_range, 250.0);
    assert_eq!(cb.auto_change_foe_chance, 2.0);
    assert_eq!(cb.states.len(), 1);
    let (index, state) = cb.state_named("Default").unwrap();
    assert_eq!(index, 0);
    let bands = state.bands(Medium::Land);
    assert_eq!(bands.len(), 2);
    assert!(state.bands(Medium::Air).is_empty());
    assert_eq!(bands[0].name, "Slash");
    assert_eq!(bands[0].distance, 3.0);
    assert!(bands[0].mover.is_none());
    assert_eq!(bands[0].period, Some(Graph::Constant(3.0)));
    assert_eq!(bands[0].velocity.speed, 1.5);
    assert_eq!(bands[0].velocity.acceleration, 1.0);
    assert!(matches!(
        &bands[0].handler.lists[0].actions[0].kind,
        ActionKind::Melee { id } if id == "Slash"
    ));
    let mover = bands[1].mover.as_ref().unwrap();
    assert_eq!(mover.kind, MoverKind::TowardsFoe);
    assert_eq!(mover.class, "CMCTowardsFoe");
    let actions = &bands[1].handler.list(&Moment::Action).unwrap().actions;
    assert_eq!(actions[0].kind, ActionKind::NoAction);
    assert_eq!(actions[1].kind, ActionKind::PassOn);
    assert_eq!(actions[1].weight, 3.0);
}

#[test]
fn terms_and_unknown_classes_are_kept_not_dropped() {
    let cb = read_behavior(&sample()).unwrap();
    let damage = &cb.handler.list(&Moment::Damage).unwrap().actions[0];
    let term = damage.term.as_ref().unwrap();
    assert!(term.not_true);
    assert_eq!(
        term.kind,
        TermKind::Health {
            observation: 4,
            value: 20,
            accumulative: false
        }
    );
    let wide = &cb.handler.list(&Moment::Action).unwrap().actions[0];
    assert_eq!(
        wide.kind,
        ActionKind::Unknown {
            class: "SBAMystery".into()
        }
    );
    let mut classes = Vec::new();
    cb.visit_actions(&mut |a| classes.push(a.kind.class_name().to_string()));
    assert!(classes.contains(&"SBAMystery".to_string()));
    assert!(classes.contains(&"CBANoAction".to_string()));
}

#[test]
fn a_nested_list_and_a_combiner_are_walked() {
    let leaf = |class: &str| obj(class, vec![m("CBAValidityTerm", "vt_bNotTrue", int(0))]);
    let combiner = obj(
        "CBAVTTermCombiner",
        vec![
            m("CBAValidityTerm", "vt_bNotTrue", int(0)),
            m("CBAVTTermCombiner", "tc_pTermA", leaf("CBAVTFoeIsPlayer")),
            m("CBAVTTermCombiner", "tc_pTermB", leaf("CBAVTSomethingNew")),
            m("CBAVTTermCombiner", "vtr_tcTermCombineOperation", int(0)),
        ],
    );
    let mut list = action_base(1.0, combiner);
    list.push(m(
        "SBAList",
        "bal_strName",
        ParamValue::Text("group".into()),
    ));
    list.push(m(
        "CBAList",
        "bal_abaActions",
        ParamValue::List(vec![
            plain("SBADie", 1.0),
            melee("Kick", 2.0, ParamValue::Null),
        ]),
    ));
    let root = behavior_root(
        vec![],
        handler(vec![("Born", vec![obj("SBAList", list)])]),
        ParamValue::Null,
    );
    let cb = read_behavior(&root).unwrap();
    let mut seen = Vec::new();
    cb.visit_actions(&mut |a| seen.push(a.kind.class_name().to_string()));
    assert_eq!(seen, ["SBAList", "SBADie", "SBAMelee"]);
    let group = &cb.handler.lists[0].actions[0];
    let term = group.term.as_ref().unwrap();
    let mut terms = Vec::new();
    term.visit(&mut |t| terms.push(t.kind.class_name().to_string()));
    assert_eq!(
        terms,
        ["CBAVTTermCombiner", "CBAVTFoeIsPlayer", "CBAVTSomethingNew"]
    );
}

#[test]
fn damaged_trees_are_refused_not_guessed() {
    // Inheritance is unspecified: refuse a non-null base.
    let based = behavior_root(vec![], handler(vec![]), value_graph(1.0));
    assert!(read_behavior(&based).is_err());
    // A wrong root class.
    let mut root = sample();
    root.class = "CEntityParams".into();
    assert!(read_behavior(&root).is_err());
    // A missing member.
    let mut root = sample();
    root.members.retain(|m| m.name != "cb_fActiveRange");
    assert!(read_behavior(&root).is_err());
    // A wrong member type.
    let mut root = sample();
    for member in &mut root.members {
        if member.name == "cb_idName" {
            member.value = flt(1.0);
        }
    }
    assert!(read_behavior(&root).is_err());
    // Bytes that are not a container.
    assert!(CharacterBehavior::from_bytes(b"not a behavior file").is_err());
    assert!(CharacterBehavior::from_bytes(&[]).is_err());
}

#[test]
fn graphs_evaluate_constants_and_linear_points() {
    assert_eq!(Graph::Constant(2.5).value(100.0), Some(2.5));
    let g = Graph::Linear {
        x_scale: 1.0,
        y_scale: 2.0,
        points: vec![(0.0, 0.0), (10.0, 5.0)],
    };
    assert_eq!(g.value(-1.0), Some(0.0));
    assert_eq!(g.value(5.0), Some(5.0));
    assert_eq!(g.value(50.0), Some(10.0));
    let other = Graph::Other {
        class: "CSineGraph".into(),
        scale: 30.0,
        points: vec![],
    };
    assert_eq!(other.value(1.0), None);
    assert_eq!(other.class_name(), "CSineGraph");
    assert_eq!(Moment::from_name("Idle"), Moment::Idle);
    assert_eq!(Moment::from_name(""), Moment::Empty);
    assert_eq!(Moment::from_name("Weird"), Moment::Other("Weird".into()));
}

#[test]
fn a_synthetic_file_decodes_through_the_whole_stack() {
    let cb = CharacterBehavior::from_bytes(&crate::synthetic::behavior_file()).unwrap();
    assert_eq!(cb.name, "Synthetic");
    assert_eq!(cb.alignment, 1);
    assert_eq!(cb.active_range, 250.0);
    assert_eq!(cb.auto_change_foe_chance, 2.0);
    assert_eq!(cb.initial_reaction_period, -1.0);
    let wide = &cb.handler.list(&Moment::Action).unwrap().actions;
    assert_eq!(wide.len(), 1);
    assert_eq!(wide[0].kind, ActionKind::NoAction);
    let (_, state) = cb.state_named("Default").unwrap();
    let bands = state.bands(Medium::Land);
    assert_eq!(bands.len(), 1);
    assert!(state.bands(Medium::Air).is_empty());
    let slash = &bands[0];
    assert_eq!(slash.name, "Slash");
    assert_eq!(slash.distance, 3.0);
    assert_eq!(slash.mover.as_ref().unwrap().kind, MoverKind::TowardsFoe);
    assert_eq!(slash.period, Some(Graph::Constant(3.0)));
    assert_eq!(slash.period_randomize, 0.25);
    assert_eq!(slash.velocity.speed, 1.5);
    let actions = &slash.handler.list(&Moment::Action).unwrap().actions;
    assert!(matches!(&actions[0].kind, ActionKind::Melee { id } if id == "Slash"));
    let term = actions[0].term.as_ref().unwrap();
    assert!(term.not_true);
    assert_eq!(
        term.kind,
        TermKind::Health {
            observation: 4,
            value: 20,
            accumulative: false
        }
    );
    assert_eq!(actions[1].kind, ActionKind::NoAction);
    assert_eq!(actions[1].weight, 2.0);
}

#[test]
fn a_damaged_synthetic_file_never_panics() {
    let bytes = crate::synthetic::behavior_file();
    for cut in 0..bytes.len() {
        let _ = CharacterBehavior::from_bytes(&bytes[..cut]);
    }
    for at in 0..bytes.len() {
        let mut copy = bytes.clone();
        copy[at] ^= 0xA5;
        let _ = CharacterBehavior::from_bytes(&copy);
    }
}

// ---- the real install ---------------------------------------------------------------------------

fn all_cb_files(vfs: &dyn Vfs) -> Vec<VfsPath> {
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

/// Data-gated: every `.cb` of the retail install loads, and the counts are the ones of the specs
/// (`ai.md`, `behavior-action-choice.md`, `brain-movement.md`). Unknown classes are counted and
/// listed; the shipped data has none. Skips without `SS2_DATA_DIR`.
#[test]
fn every_cb_file_of_the_real_install_loads() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let paths = all_cb_files(&vfs);
    let mut failures = Vec::new();
    let mut files = 0usize;
    let mut states = 0usize;
    let mut bands: BTreeMap<Medium, usize> = BTreeMap::new();
    let mut ascending_lists = 0usize;
    let mut lists = 0usize;
    let mut bands_without_mover = 0usize;
    let mut movers: BTreeMap<String, usize> = BTreeMap::new();
    let mut actions: BTreeMap<String, usize> = BTreeMap::new();
    let mut terms: BTreeMap<String, usize> = BTreeMap::new();
    let mut moments: BTreeMap<String, usize> = BTreeMap::new();
    let mut graph_classes: BTreeMap<String, usize> = BTreeMap::new();
    let mut period_values: BTreeMap<String, usize> = BTreeMap::new();
    let mut unknown: Vec<String> = Vec::new();
    for path in &paths {
        let bytes = vfs.read(path).unwrap();
        let cb = match CharacterBehavior::from_bytes(&bytes) {
            Ok(cb) => cb,
            Err(e) => {
                failures.push(format!("{}: {e}", path.as_str()));
                continue;
            }
        };
        files += 1;
        states += cb.states.len();
        let mut count_handler = |h: &MomentHandler| {
            for l in &h.lists {
                *moments.entry(format!("{:?}", l.moment)).or_default() += 1;
            }
        };
        count_handler(&cb.handler);
        for s in &cb.states {
            count_handler(&s.handler);
            for medium in Medium::ALL {
                let list = s.bands(medium);
                *bands.entry(medium).or_default() += list.len();
                if !list.is_empty() {
                    lists += 1;
                    if list.windows(2).all(|w| w[0].distance < w[1].distance) {
                        ascending_lists += 1;
                    }
                }
                for b in list {
                    count_handler(&b.handler);
                    match &b.mover {
                        Some(m) => {
                            *movers.entry(m.class.clone()).or_default() += 1;
                            if m.kind == MoverKind::Other {
                                unknown.push(format!("mover {} in {}", m.class, path.as_str()));
                            }
                        }
                        None => bands_without_mover += 1,
                    }
                    match &b.period {
                        Some(g) => {
                            *graph_classes.entry(g.class_name().into()).or_default() += 1;
                            if let Some(v) = g.value(0.5) {
                                *period_values.entry(format!("{v}")).or_default() += 1;
                            }
                        }
                        None => *graph_classes.entry("(none)".into()).or_default() += 1,
                    }
                }
            }
        }
        cb.visit_actions(&mut |a| {
            *actions.entry(a.kind.class_name().into()).or_default() += 1;
            if let ActionKind::Unknown { class } = &a.kind {
                unknown.push(format!("action {class} in {}", path.as_str()));
            }
            if let Some(t) = &a.term {
                t.visit(&mut |t| {
                    *terms.entry(t.kind.class_name().into()).or_default() += 1;
                    if let TermKind::Unknown { class } = &t.kind {
                        unknown.push(format!("term {class} in {}", path.as_str()));
                    }
                });
            }
        });
    }
    eprintln!(
        "{files} of {} files, {states} states, bands per medium {bands:?} ({ascending_lists} of {lists} non-empty lists strictly ascending), {bands_without_mover} bands without a mover\n\
         movers {movers:?}\nactions {actions:?}\nterms {terms:?}\nmoments {moments:?}\nperiod graphs {graph_classes:?}\nperiod values {period_values:?}\nunknown classes ({}): {unknown:?}\nfailures: {failures:?}",
        paths.len(),
        unknown.len()
    );
    assert!(
        failures.is_empty(),
        "first failures: {:?}",
        &failures[..failures.len().min(3)]
    );
    assert!(unknown.is_empty(), "unknown classes: {unknown:?}");
    assert_eq!(files, 82);
    assert_eq!(states, 134);
    assert_eq!(bands.values().sum::<usize>(), 381);
    assert_eq!(ascending_lists, lists, "every band list is ascending");
    assert_eq!(lists, 132);
    assert_eq!(bands_without_mover, 57);
    // `ai.md`: 381 bands; the movers of the bands; the action classes of the lists.
    assert_eq!(bands.get(&Medium::Land), Some(&333));
    assert_eq!(bands.get(&Medium::Air), Some(&48));
    assert_eq!(movers.get("CMCTowardsFoe"), Some(&227));
    assert_eq!(movers.get("CMCCircleAroundFoe"), Some(&26));
    assert_eq!(actions.get("SBAShoot"), Some(&112));
    assert_eq!(actions.get("SBAMelee"), Some(&67));
    assert_eq!(actions.get("CBANoAction"), Some(&192));
    assert_eq!(actions.get("CBADefaultAction"), Some(&131));
    assert_eq!(actions.get("SBAList"), Some(&42));
    // `behavior-action-choice.md` section 5: 110 term objects.
    assert_eq!(terms.values().sum::<usize>(), 110);
    assert_eq!(terms.get("SBAVTHealth"), Some(&51));
    // 381 constant period graphs.
    assert_eq!(graph_classes.get("CValueGraph"), Some(&381));
    assert_eq!(period_values.get("0"), Some(&83));
}

/// Data-gated: Kleer, the worked example of `ai.md`.
#[test]
fn kleer_is_the_worked_example_of_the_spec() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let path = VfsPath::new("content/serioussam2/databases/behaviors/enemies/kleer.cb").unwrap();
    let cb = CharacterBehavior::from_bytes(&vfs.read(&path).unwrap()).unwrap();
    assert_eq!(cb.name, "Kleer");
    assert_eq!(cb.active_range, 250.0);
    assert_eq!(cb.states.len(), 2);
    let (_, default) = cb.state_named("Default").unwrap();
    let names: Vec<(&str, f32)> = default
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
    let (_, shooter) = cb.state_named("Shooter").unwrap();
    assert_eq!(shooter.bands(Medium::Land).len(), 3);
    let middle = &shooter.bands(Medium::Land)[1];
    assert_eq!(middle.mover.as_ref().unwrap().kind, MoverKind::DontMove);
    assert_eq!(middle.period_randomize, 0.5);
    let list = middle.handler.list(&Moment::Action).unwrap();
    assert_eq!(list.actions[0].kind, ActionKind::PassOn);
    assert_eq!(list.actions[0].weight, 4.0);
    assert_eq!(list.actions[1].kind, ActionKind::NoAction);
    let wide = cb.handler.list(&Moment::Action).unwrap();
    assert!(matches!(&wide.actions[0].kind, ActionKind::Shoot(s) if s.id == "Chainballs"));
}

/// Data-gated: damaged copies of a real file never panic (fuzz-style truncation and bit flips).
#[test]
fn damaged_real_files_never_panic() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let path = VfsPath::new("content/serioussam2/databases/behaviors/enemies/kleer.cb").unwrap();
    let bytes = vfs.read(&path).unwrap();
    for cut in (0..bytes.len()).step_by(37) {
        let _ = CharacterBehavior::from_bytes(&bytes[..cut]);
    }
    for at in (0..bytes.len()).step_by(53) {
        let mut copy = bytes.clone();
        copy[at] ^= 0xFF;
        let _ = CharacterBehavior::from_bytes(&copy);
    }
}
