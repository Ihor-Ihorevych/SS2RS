use ss2_core::math::Vec3;
use ss2_sim::{EntityId, Record, RecordMember, RecordValue, Transform};

use super::INSTAKILL_DAMAGE;
use crate::entities::{GameplayWorld, player_entity_id};
use crate::macros::{ActionOutcome, MacroValue};
use crate::projectile::{DamageHit, DamageTarget, DamageType, TargetId};

fn puppet_at(id: u32, position: [f32; 3], health: i64) -> Record {
    aligned_puppet_at(id, position, health, 1)
}

fn aligned_puppet_at(id: u32, position: [f32; 3], health: i64, alignment: i64) -> Record {
    Record {
        placement: Some(Transform::from_translation(position)),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Puppet".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(health))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(health))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member(
        "SPuppetEntity",
        "en_baAlignment",
        RecordValue::Int(alignment),
    )
}

/// A puppet a spawner owns as its template (`SPuppetEntity.30` set): dormant, no runtime.
fn template_at(id: u32, health: i64) -> Record {
    puppet_at(id, [0.0, 0.0, 0.0], health).member(
        "SPuppetEntity",
        "30",
        RecordValue::Ref(Some(999)),
    )
}

fn static_model(id: u32, position: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(position)),
        ..Record::new(id, "CStaticModelEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Model".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

use crate::player_hull::PlayerHull;

const NO_TURN: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

fn locator_at(
    id: u32,
    position: [f32; 3],
    rotation: [f32; 4],
    stretch: [f32; 3],
    sphere: bool,
) -> Record {
    Record {
        placement: Some(Transform {
            rotation,
            translation: position,
        }),
        ..Record::new(id, "SLocatorEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("Locator".into()),
    )
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member(
        "CLocatorProperties",
        "ep_bSphere",
        RecordValue::Int(i64::from(sphere)),
    )
    .member(
        "CLocatorProperties",
        "ep_vStretch",
        RecordValue::Struct(vec![
            RecordMember::new("Vector3f", "1", RecordValue::Float(stretch[0].into())),
            RecordMember::new("Vector3f", "2", RecordValue::Float(stretch[1].into())),
            RecordMember::new("Vector3f", "3", RecordValue::Float(stretch[2].into())),
        ]),
    )
}

fn spawn(world: &mut GameplayWorld, records: &[Record]) -> Vec<EntityId> {
    world
        .spawn_records(records)
        .entities
        .iter()
        .map(|&(_, e)| e.unwrap_or(EntityId::NULL))
        .collect()
}

fn hit(amount: f32) -> DamageHit {
    DamageHit {
        impulse: None,
        amount,
        damage_type: DamageType::from_raw(19),
        dealer: TargetId(0),
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    }
}

fn damage(world: &mut GameplayWorld, amount: f32) {
    for t in world.damage_targets_mut() {
        t.receive_damage(hit(amount));
    }
}

fn call(
    world: &mut GameplayWorld,
    target: MacroValue,
    name: &str,
    args: &[MacroValue],
) -> Option<MacroValue> {
    world.call_macro_for_test(target, name, args)
}

fn e(id: EntityId) -> MacroValue {
    MacroValue::Entity(id)
}

fn group(ids: &[EntityId]) -> MacroValue {
    MacroValue::Entities(ids.to_vec())
}

fn ids4() -> [EntityId; 4] {
    [100, 101, 102, 103].map(|i| EntityId::new(i, 0))
}

// ---- IsInside (the root cause of the 250 runtime misses) ---------------------------------

#[test]
fn is_inside_a_null_probe_is_false_not_unanswered() {
    // `Player = GetClosestPlayer(DoorLocator, 10)` is NULL with nobody in range, and the call
    // `DoorLocator.IsInside(Player)` then has to answer false, so the script takes its `else`.
    let mut world = GameplayWorld::new();
    let l = spawn(
        &mut world,
        &[locator_at(1, [0.0; 3], NO_TURN, [4.0; 3], false)],
    )[0];
    assert_eq!(
        call(&mut world, e(l), "IsInside", &[MacroValue::Null]),
        Some(MacroValue::Bool(false))
    );
    assert_eq!(
        call(&mut world, e(l), "IsInside", &[]),
        Some(MacroValue::Bool(false)),
        "no argument at all is a null probe too"
    );
    // A handle that no longer resolves (a destroyed entity) is the same.
    assert_eq!(
        call(&mut world, e(l), "IsInside", &[e(EntityId::new(9_999, 3))]),
        Some(MacroValue::Bool(false))
    );
}

#[test]
fn is_inside_still_has_no_answer_for_a_receiver_that_is_no_volume() {
    let mut world = GameplayWorld::new();
    let p = spawn(&mut world, &[puppet_at(1, [0.0; 3], 100)])[0];
    assert_eq!(
        call(&mut world, e(p), "IsInside", &[MacroValue::Null]),
        None
    );
}

#[test]
fn is_inside_answers_for_any_entity_the_model_places_not_only_the_player() {
    let mut world = GameplayWorld::new();
    let ents = spawn(
        &mut world,
        &[
            locator_at(1, [10.0, 0.0, 0.0], NO_TURN, [4.0; 3], false),
            static_model(2, [11.0, 0.0, 0.0]),
            static_model(3, [30.0, 0.0, 0.0]),
        ],
    );
    assert_eq!(
        call(&mut world, e(ents[0]), "IsInside", &[e(ents[1])]),
        Some(MacroValue::Bool(true))
    );
    assert_eq!(
        call(&mut world, e(ents[0]), "IsInside", &[e(ents[2])]),
        Some(MacroValue::Bool(false))
    );
}

#[test]
fn a_box_locator_is_its_full_stretch_in_size_and_follows_its_rotation() {
    let mut world = GameplayWorld::new();
    // Stretch (4, 2, 2): half-extents (2, 1, 1). Turned a quarter turn about +Y the long axis
    // lies along world z.
    let s = std::f32::consts::FRAC_1_SQRT_2;
    let ents = spawn(
        &mut world,
        &[
            locator_at(1, [0.0; 3], NO_TURN, [4.0, 2.0, 2.0], false),
            locator_at(2, [0.0; 3], [0.0, s, 0.0, s], [4.0, 2.0, 2.0], false),
        ],
    );
    let inside = |l: EntityId, p: Vec3| world.locator_is_inside(l, p);
    assert_eq!(inside(ents[0], Vec3::new(1.9, 0.9, 0.9)), Some(true));
    assert_eq!(inside(ents[0], Vec3::new(2.1, 0.0, 0.0)), Some(false));
    assert_eq!(inside(ents[0], Vec3::new(0.0, 1.1, 0.0)), Some(false));
    assert_eq!(inside(ents[1], Vec3::new(0.0, 0.0, 1.9)), Some(true));
    assert_eq!(inside(ents[1], Vec3::new(1.9, 0.0, 0.0)), Some(false));
}

#[test]
fn a_sphere_locator_has_half_its_stretch_x_as_radius() {
    let mut world = GameplayWorld::new();
    let l = spawn(
        &mut world,
        &[locator_at(1, [0.0; 3], NO_TURN, [6.0, 1.0, 1.0], true)],
    )[0];
    assert_eq!(
        world.locator_is_inside(l, Vec3::new(2.9, 0.0, 0.0)),
        Some(true)
    );
    assert_eq!(
        world.locator_is_inside(l, Vec3::new(2.5, 2.0, 0.0)),
        Some(false)
    );
}

#[test]
fn a_door_script_takes_its_else_branch_when_nobody_is_near() {
    use ss2_sim::wld_macro::{
        BoolExpr, MacroBlock, MacroFunction, MacroHandler, MacroProgram, MacroStatement,
        MacroVariant, ObjExpr,
    };

    let mut world = GameplayWorld::new();
    let ents = spawn(
        &mut world,
        &[
            locator_at(1, [0.0; 3], NO_TURN, [4.0; 3], false),
            Record::new(2, "CMacroEntity"),
            Record::new(3, "CWorldInfoEntity"),
        ],
    );
    let assign = |v: i64| MacroStatement::Assign {
        var: "Status".into(),
        value: ObjExpr::Int(v),
    };
    // Every 0.1 s: `Player = WorldInfo.GetClosestPlayer(DoorLocator, 10)`;
    // `If DoorLocator.IsInside(Player) { Status = 1 } else { Status = 2 }`.
    let program = std::sync::Arc::new(MacroProgram {
        functions: vec![MacroFunction {
            name: "Main".into(),
            class: String::new(),
            body: MacroBlock {
                id: 0,
                statements: vec![MacroStatement::Wait(BoolExpr::False)],
            },
            handlers: vec![MacroHandler {
                id: 1,
                condition: BoolExpr::Every(Box::new(BoolExpr::Time(ObjExpr::Float(0.1)))),
                body: MacroBlock {
                    id: 2,
                    statements: vec![
                        MacroStatement::Assign {
                            var: "Player".into(),
                            value: ObjExpr::Call {
                                object: Some(Box::new(ObjExpr::Var("WorldInfo".into()))),
                                name: "GetClosestPlayer".into(),
                                args: vec![
                                    MacroVariant::Var("DoorLocator".into()),
                                    MacroVariant::Int(10),
                                ],
                            },
                        },
                        MacroStatement::If {
                            clauses: vec![(
                                BoolExpr::Object(ObjExpr::Call {
                                    object: Some(Box::new(ObjExpr::Var("DoorLocator".into()))),
                                    name: "IsInside".into(),
                                    args: vec![MacroVariant::Var("Player".into())],
                                }),
                                MacroBlock {
                                    id: 3,
                                    statements: vec![assign(1)],
                                },
                            )],
                            otherwise: Some(MacroBlock {
                                id: 4,
                                statements: vec![assign(2)],
                            }),
                        },
                    ],
                },
            }],
        }],
    });
    world.add_macro_instance(
        ents[1],
        program,
        "Main",
        [
            ("DoorLocator".to_string(), e(ents[0])),
            ("WorldInfo".to_string(), e(ents[2])),
        ]
        .into(),
    );
    // The player is far: no closest player within 10, the probe is NULL, the answer false.
    world.sync_player(0, Vec3::new(1.0e6, 0.0, 0.0), true, 100.0);
    for _ in 0..30 {
        world.think_triggers(1.0 / 60.0, Vec3::new(1.0e6, 0.0, 0.0));
    }
    assert_eq!(
        world.macros().variable(0, "Status"),
        Some(&MacroValue::Int(2))
    );
    assert!(
        !world.macros().unsupported().contains_key("Call IsInside"),
        "{:?}",
        world.macros().unsupported()
    );
    // Step inside: the same script now finds the player and answers true.
    world.sync_player(0, Vec3::new(1.0, 0.0, 0.0), true, 100.0);
    for _ in 0..30 {
        world.think_triggers(1.0 / 60.0, Vec3::new(1.0, 0.0, 0.0));
    }
    assert_eq!(
        world.macros().variable(0, "Status"),
        Some(&MacroValue::Int(1))
    );
}

// ---- health ----------------------------------------------------------------------------------

#[test]
fn health_getters_read_a_live_puppet_and_follow_damage() {
    let mut world = GameplayWorld::new();
    let p = spawn(&mut world, &[puppet_at(1, [0.0; 3], 100)])[0];
    assert_eq!(
        call(&mut world, e(p), "macGetHealth", &[]),
        Some(MacroValue::Int(100))
    );
    assert_eq!(
        call(&mut world, e(p), "macGetNominalHealth", &[]),
        Some(MacroValue::Int(100))
    );
    damage(&mut world, 30.0);
    assert_eq!(
        call(&mut world, e(p), "macGetHealth", &[]),
        Some(MacroValue::Int(70))
    );
    assert_eq!(
        call(&mut world, e(p), "macGetNominalHealth", &[]),
        Some(MacroValue::Int(100)),
        "nominal health does not move with damage"
    );
}

/// T09-020e: `GetLastDamage` of a character is what its last hit took (0 before any): the Dragon
/// of `5_7_bossarena` cries out at a hit of 5000 or more.
#[test]
fn last_damage_of_a_puppet_is_what_its_last_hit_took() {
    let mut world = GameplayWorld::new();
    let p = spawn(&mut world, &[puppet_at(1, [0.0; 3], 10_000)])[0];
    assert_eq!(
        call(&mut world, e(p), "GetLastDamage", &[]),
        Some(MacroValue::Int(0))
    );
    damage(&mut world, 5_000.0);
    assert_eq!(
        call(&mut world, e(p), "GetLastDamage", &[]),
        Some(MacroValue::Int(5_000))
    );
    damage(&mut world, 30.0);
    assert_eq!(
        call(&mut world, e(p), "GetLastDamage", &[]),
        Some(MacroValue::Int(30))
    );
}

#[test]
fn a_puppet_with_a_sliver_of_health_is_still_at_least_one() {
    let mut world = GameplayWorld::new();
    let p = spawn(&mut world, &[puppet_at(1, [0.0; 3], 100)])[0];
    world.puppets.get_mut(&p).unwrap().health = 0.25;
    assert_eq!(world.script_health(p), Some(1));
}

#[test]
fn health_of_a_dead_puppet_is_not_positive_before_and_after_it_is_removed() {
    let mut world = GameplayWorld::new();
    let p = spawn(&mut world, &[puppet_at(1, [0.0; 3], 50)])[0];
    damage(&mut world, 80.0);
    let dead = world.script_health(p).unwrap();
    assert!(dead <= 0, "{dead}");
    assert_eq!(world.sync_deaths(), 1);
    // The handle no longer resolves: a null handle reads 0 for both.
    assert_eq!(world.script_health(p), Some(0));
    assert_eq!(world.script_nominal_health(p), Some(0));
}

#[test]
fn a_hidden_puppet_still_reports_its_health() {
    let mut world = GameplayWorld::new();
    let p = spawn(&mut world, &[puppet_at(1, [0.0; 3], 80)])[0];
    world.puppets.get_mut(&p).unwrap().hidden = true;
    assert_eq!(world.script_health(p), Some(80));
    assert_eq!(world.script_nominal_health(p), Some(80));
}

#[test]
fn a_dormant_template_has_no_health_yet_but_its_records_nominal() {
    let mut world = GameplayWorld::new();
    let t = spawn(&mut world, &[template_at(1, 250)])[0];
    assert_eq!(world.puppet_count(), 0, "dormant: no runtime");
    assert_eq!(world.script_health(t), Some(0));
    assert_eq!(world.script_nominal_health(t), Some(250));
}

#[test]
fn the_player_answers_its_own_health_and_a_fixed_nominal() {
    let mut world = GameplayWorld::new();
    let pl = world.sync_player(0, Vec3::ZERO, true, 61.5);
    assert_eq!(
        call(&mut world, e(pl), "macGetHealth", &[]),
        Some(MacroValue::Int(62))
    );
    assert_eq!(
        call(&mut world, e(pl), "macGetNominalHealth", &[]),
        Some(MacroValue::Int(100))
    );
}

#[test]
fn health_of_something_that_is_no_puppet_is_unanswered() {
    let mut world = GameplayWorld::new();
    let m = spawn(&mut world, &[static_model(1, [0.0; 3])])[0];
    assert_eq!(call(&mut world, e(m), "macGetHealth", &[]), None);
    assert_eq!(
        call(&mut world, MacroValue::Null, "macGetHealth", &[]),
        None
    );
}

#[test]
fn is_destroyed_of_a_puppet_is_not_alive() {
    let mut world = GameplayWorld::new();
    let ents = spawn(
        &mut world,
        &[puppet_at(1, [0.0; 3], 10), template_at(2, 10)],
    );
    let destroyed = |w: &mut GameplayWorld, id| call(w, e(id), "IsDestroyed", &[]);
    assert_eq!(
        destroyed(&mut world, ents[0]),
        Some(MacroValue::Bool(false))
    );
    assert_eq!(destroyed(&mut world, ents[1]), Some(MacroValue::Bool(true)));
    damage(&mut world, 99.0);
    assert_eq!(destroyed(&mut world, ents[0]), Some(MacroValue::Bool(true)));
}

#[test]
fn is_destroyed_of_what_cannot_break_or_is_gone() {
    let mut world = GameplayWorld::new();
    let ents = spawn(
        &mut world,
        &[puppet_at(1, [0.0; 3], 10), static_model(2, [1.0, 0.0, 0.0])],
    );
    let destroyed = |w: &mut GameplayWorld, id| call(w, e(id), "IsDestroyed", &[]);
    // A static model that is not on the roster of the breakable ones stands for good.
    assert_eq!(
        destroyed(&mut world, ents[1]),
        Some(MacroValue::Bool(false))
    );
    // A puppet that died is gone from the model at once: still destroyed, and a handle to it
    // compares equal to NULL (T09-172).
    damage(&mut world, 99.0);
    world.sync_deaths();
    assert_eq!(destroyed(&mut world, ents[0]), Some(MacroValue::Bool(true)));
    assert!(world.is_gone(ents[0]));
    assert!(!world.is_gone(ents[1]));
    // The player and a null handle are never gone.
    assert!(!world.is_gone(player_entity_id(0)));
    assert!(!world.is_gone(EntityId::NULL));
}

#[test]
fn the_game_is_single_player_until_co_op_lands() {
    let mut world = GameplayWorld::new();
    let ask = |w: &mut GameplayWorld| call(w, MacroValue::Null, "macIsSinglePlayer", &[]);
    assert_eq!(ask(&mut world), Some(MacroValue::Bool(true)));
}

// ---- distance ---------------------------------------------------------------------------------

#[test]
fn distance_is_the_length_between_two_placements() {
    let mut world = GameplayWorld::new();
    let ents = spawn(
        &mut world,
        &[
            puppet_at(1, [0.0, 0.0, 0.0], 10),
            static_model(2, [3.0, 0.0, 4.0]),
        ],
    );
    let dist = |w: &mut GameplayWorld, a, b| call(w, MacroValue::Null, "macGetDistance", &[a, b]);
    assert_eq!(
        dist(&mut world, e(ents[0]), e(ents[1])),
        Some(MacroValue::Float(5.0))
    );
    let pl = world.sync_player(0, Vec3::new(0.0, 12.0, 0.0), true, 100.0);
    assert_eq!(
        dist(&mut world, e(ents[0]), e(pl)),
        Some(MacroValue::Float(12.0))
    );
}

/// T09-020c: `macGetViewAngle` from a puppet facing -Z: a heading positive to the left, the pitch
/// up, in degrees; `macGetX` and `macGetY` read them out of the vector.
#[test]
fn view_angle_is_heading_and_pitch_in_the_looker_s_frame() {
    let mut world = GameplayWorld::new();
    let ents = spawn(
        &mut world,
        &[
            puppet_at(1, [0.0, 0.0, 0.0], 10),
            static_model(2, [-10.0, 0.0, -10.0]),
            static_model(3, [10.0, 0.0, -10.0]),
            static_model(4, [0.0, 10.0, -10.0]),
            static_model(5, [-1.0, 10.0, 0.0]),
        ],
    );
    let part = |w: &mut GameplayWorld, to: EntityId, which: &str| {
        let angle = call(w, MacroValue::Null, "macGetViewAngle", &[e(ents[0]), e(to)]).unwrap();
        match call(w, MacroValue::Null, which, &[angle]) {
            Some(MacroValue::Float(v)) => v,
            other => panic!("{other:?}"),
        }
    };
    assert!(
        (part(&mut world, ents[1], "macGetX") - 45.0).abs() < 1e-3,
        "left"
    );
    assert!(
        (part(&mut world, ents[2], "macGetX") + 45.0).abs() < 1e-3,
        "right"
    );
    assert!(part(&mut world, ents[3], "macGetX").abs() < 1e-3);
    assert!(
        (part(&mut world, ents[3], "macGetY") - 45.0).abs() < 1e-3,
        "up"
    );
    // T09-259: within 0.99 of straight up there is no heading.
    assert!(part(&mut world, ents[4], "macGetX").abs() < 1e-3);
    // A null handle: nothing.
    assert_eq!(
        call(
            &mut world,
            MacroValue::Null,
            "macGetViewAngle",
            &[e(ents[0]), MacroValue::Null]
        ),
        Some(MacroValue::Position([0.0; 3]))
    );
    assert_eq!(
        call(
            &mut world,
            MacroValue::Null,
            "macLenV3f",
            &[MacroValue::Position([3.0, 0.0, 4.0])]
        ),
        Some(MacroValue::Float(5.0))
    );
}

#[test]
fn distance_with_a_null_or_vanished_handle_is_minus_one() {
    let mut world = GameplayWorld::new();
    let p = spawn(&mut world, &[puppet_at(1, [0.0; 3], 10)])[0];
    let dist = |w: &mut GameplayWorld, a, b| call(w, MacroValue::Null, "macGetDistance", &[a, b]);
    let none = Some(MacroValue::Float(-1.0));
    assert_eq!(dist(&mut world, e(p), MacroValue::Null), none);
    assert_eq!(dist(&mut world, MacroValue::Null, e(p)), none);
    assert_eq!(dist(&mut world, e(p), e(EntityId::new(7_777, 1))), none);
    assert_eq!(
        call(&mut world, MacroValue::Null, "macGetDistance", &[]),
        none
    );
}

// ---- groups -----------------------------------------------------------------------------------

#[test]
fn group_count_index_member_and_membership() {
    let mut world = GameplayWorld::new();
    let [a, b, c, _] = ids4();
    let g = group(&[a, b, c]);
    let q = |w: &mut GameplayWorld, name: &str, args: &[MacroValue]| {
        call(w, MacroValue::Null, name, args)
    };
    let int = |i| Some(MacroValue::Int(i));
    assert_eq!(
        q(&mut world, "macGetMembersCount", std::slice::from_ref(&g)),
        int(3)
    );
    assert_eq!(q(&mut world, "macGetMembersCount", &[e(a)]), int(1));
    assert_eq!(
        q(&mut world, "macGetMembersCount", &[MacroValue::Null]),
        int(0)
    );
    assert_eq!(q(&mut world, "macGetMembersCount", &[group(&[])]), int(0));
    assert_eq!(
        q(&mut world, "macGetMemberIndex", &[g.clone(), e(c)]),
        int(2)
    );
    assert_eq!(
        q(
            &mut world,
            "macGetMemberIndex",
            &[g.clone(), e(EntityId::new(5, 0))]
        ),
        int(-1)
    );
    assert_eq!(
        q(&mut world, "macIsMember", &[g.clone(), e(b)]),
        Some(MacroValue::Bool(true))
    );
    assert_eq!(
        q(&mut world, "macIsMember", &[g.clone(), MacroValue::Null]),
        Some(MacroValue::Bool(false))
    );
    assert_eq!(
        q(&mut world, "macGetMember", &[g.clone(), MacroValue::Int(1)]),
        Some(e(b))
    );
    assert_eq!(
        q(&mut world, "macGetMember", &[g.clone(), MacroValue::Int(3)]),
        Some(MacroValue::Null)
    );
    assert_eq!(
        q(&mut world, "macGetMember", &[g, MacroValue::Int(-1)]),
        Some(MacroValue::Null)
    );
}

#[test]
fn adding_to_a_group_skips_what_it_already_holds() {
    let mut world = GameplayWorld::new();
    let [a, b, c, d] = ids4();
    let add = |w: &mut GameplayWorld, x, y| call(w, MacroValue::Null, "macAddToGroup", &[x, y]);
    assert_eq!(
        add(&mut world, group(&[a, b]), group(&[b, c, d])),
        Some(group(&[a, b, c, d]))
    );
    assert_eq!(add(&mut world, MacroValue::Null, e(a)), Some(group(&[a])));
    assert_eq!(add(&mut world, e(a), e(a)), Some(group(&[a])));
    assert_eq!(
        add(&mut world, group(&[a]), MacroValue::Null),
        Some(group(&[a]))
    );
}

#[test]
fn removing_from_a_group_moves_the_last_member_into_the_hole() {
    let mut world = GameplayWorld::new();
    let [a, b, c, d] = ids4();
    let remove =
        |w: &mut GameplayWorld, x, y| call(w, MacroValue::Null, "macRemoveFromGroup", &[x, y]);
    // The original's own removal order: `[a, b, c, d] - b` is `[a, d, c]`, not `[a, c, d]`.
    assert_eq!(
        remove(&mut world, group(&[a, b, c, d]), e(b)),
        Some(group(&[a, d, c]))
    );
    assert_eq!(
        remove(&mut world, group(&[a, b, c, d]), e(d)),
        Some(group(&[a, b, c]))
    );
    assert_eq!(
        remove(&mut world, group(&[a, b, c, d]), group(&[a, b])),
        Some(group(&[d, c]))
    );
    assert_eq!(
        remove(&mut world, group(&[a, b]), e(c)),
        Some(group(&[a, b])),
        "absent: unchanged"
    );
    assert_eq!(remove(&mut world, e(a), e(a)), Some(group(&[])));
    assert_eq!(remove(&mut world, MacroValue::Null, e(a)), Some(group(&[])));
}

// ---- BeInvulnerable ---------------------------------------------------------------------------

#[test]
fn an_invulnerable_puppet_ignores_hits_except_an_instant_kill() {
    let mut world = GameplayWorld::new();
    let p = spawn(&mut world, &[puppet_at(1, [0.0; 3], 100)])[0];
    assert_eq!(
        world.action_for_test(e(p), "BeInvulnerable", &[]),
        ActionOutcome::Done
    );
    assert!(world.puppets[&p].invulnerable, "no argument is on");
    damage(&mut world, 60.0);
    assert_eq!(world.script_health(p), Some(100));
    assert_eq!(
        world.action_for_test(e(p), "BeInvulnerable", &[MacroValue::Int(0)]),
        ActionOutcome::Done
    );
    assert!(!world.puppets[&p].invulnerable);
    damage(&mut world, 60.0);
    assert_eq!(world.script_health(p), Some(40));
    world.action_for_test(e(p), "BeInvulnerable", &[MacroValue::Int(1)]);
    damage(&mut world, 30.0);
    assert_eq!(world.script_health(p), Some(40));
    damage(&mut world, INSTAKILL_DAMAGE);
    assert!(world.script_health(p).unwrap() <= 0);
}

/// T09-144: the kill-all cheat's and the Serious Bomb's instant kill respects invulnerability.
#[test]
fn an_invulnerable_puppet_shrugs_off_a_serious_bomb() {
    let mut world = GameplayWorld::new();
    let p = spawn(&mut world, &[puppet_at(1, [0.0; 3], 100)])[0];
    world.action_for_test(e(p), "BeInvulnerable", &[]);
    for damage_type in [DamageType::SeriousBomb, DamageType::KillAllCheat] {
        let hit = DamageHit {
            impulse: None,
            amount: INSTAKILL_DAMAGE,
            damage_type,
            dealer: TargetId(0),
            direction: Vec3::ZERO,
            point: Vec3::ZERO,
        };
        assert!(!world.puppets.get_mut(&p).unwrap().receive_damage(hit));
    }
    assert_eq!(world.script_health(p), Some(100));
}

// ---- The side rule (T09-227) --------------------------------------------------------------------

fn hit_by(world: &mut GameplayWorld, victim: EntityId, dealer: TargetId, amount: f32) {
    let target = world.puppets[&victim].target_id;
    for t in world.damage_targets_mut() {
        if t.target_id() == target {
            t.receive_damage(DamageHit {
                dealer,
                ..hit(amount)
            });
        }
    }
}

#[test]
fn a_character_that_is_not_evil_takes_hits_only_from_an_evil_dealer() {
    let mut world = GameplayWorld::new();
    let with =
        |id: u32, alignment| aligned_puppet_at(id, [id as f32 * 10.0, 0.0, 0.0], 100, alignment);
    // A good and a semi-neutral Simba, a neutral animal, an evil enemy.
    let ids = spawn(
        &mut world,
        &[with(1, 0), with(2, 3), with(3, 2), with(4, 1)],
    );
    let [good, semi, neutral, evil] = [ids[0], ids[1], ids[2], ids[3]];
    let player = crate::play::PLAYER_TARGET;
    let evil_dealer = world.puppets[&evil].target_id;
    // A character that is not evil is not an enemy's dealer either.
    let neutral_dealer = world.puppets[&neutral].target_id;
    for victim in [good, semi] {
        hit_by(&mut world, victim, player, 30.0);
        hit_by(&mut world, victim, neutral_dealer, 30.0);
        assert_eq!(world.script_health(victim), Some(100), "the player's side");
        hit_by(&mut world, victim, evil_dealer, 30.0);
        assert_eq!(world.script_health(victim), Some(70), "an enemy's hit");
        hit_by(&mut world, victim, crate::projectile::NO_DEALER, 10.0);
        assert_eq!(world.script_health(victim), Some(60), "a script's damage");
    }
    hit_by(&mut world, neutral, player, 30.0);
    assert_eq!(
        world.script_health(neutral),
        Some(70),
        "a neutral takes anyone's"
    );
    hit_by(&mut world, evil, player, 30.0);
    assert_eq!(world.script_health(evil), Some(70));
    // The kill sentinel is not stopped by the rule.
    hit_by(&mut world, semi, player, INSTAKILL_DAMAGE);
    assert!(world.script_health(semi).unwrap() <= 0);
}

/// T09-015l: the flamer only sets on fire what takes damage from the shooter.
#[test]
fn a_simba_does_not_burn_but_an_enemy_does() {
    let mut world = GameplayWorld::new();
    let ids = spawn(
        &mut world,
        &[
            aligned_puppet_at(1, [0.0; 3], 100, 0),
            aligned_puppet_at(2, [10.0, 0.0, 0.0], 100, 1),
        ],
    );
    let player = crate::play::PLAYER_TARGET;
    let [simba, enemy] = [
        world.puppets[&ids[0]].target_id,
        world.puppets[&ids[1]].target_id,
    ];
    assert_eq!(world.burn_facts(simba, player).map(|f| f.1), Some(false));
    assert_eq!(world.burn_facts(enemy, player).map(|f| f.1), Some(true));
    assert_eq!(world.burn_facts(TargetId(999_999), player), None);
    assert_eq!(world.target_wading(enemy), 0.0);
}

#[test]
fn a_scripts_damage_hurts_a_simba() {
    let mut world = GameplayWorld::new();
    let simba = spawn(&mut world, &[aligned_puppet_at(1, [0.0; 3], 100, 3)])[0];
    world.action_for_test(e(simba), "macInflictDamage", &[MacroValue::Int(25)]);
    assert_eq!(world.script_health(simba), Some(75));
}

/// T09-020c: a script's damage has no dealer, so an evil puppet does not take it six times over
/// as from another evil one (Prince Chan's gong takes 5000 of his 50,000).
#[test]
fn a_scripts_damage_to_an_evil_puppet_is_not_multiplied() {
    let mut world = GameplayWorld::new();
    let boss = spawn(&mut world, &[puppet_at(1, [0.0; 3], 50_000)])[0];
    world.action_for_test(e(boss), "macInflictDamage", &[MacroValue::Int(5000)]);
    assert_eq!(world.script_health(boss), Some(45_000));
}

#[test]
fn be_invulnerable_is_taken_by_a_template_and_refused_for_other_classes() {
    let mut world = GameplayWorld::new();
    let ents = spawn(&mut world, &[template_at(1, 10), static_model(2, [0.0; 3])]);
    assert_eq!(
        world.action_for_test(e(ents[0]), "BeInvulnerable", &[]),
        ActionOutcome::Done
    );
    assert_eq!(
        world.action_for_test(e(ents[1]), "BeInvulnerable", &[]),
        ActionOutcome::Unsupported
    );
}

// ---- ReportDamage -----------------------------------------------------------------------------

fn damaged_events(world: &mut GameplayWorld) -> Vec<(String, Option<EntityId>)> {
    world.set_event_log(true);
    world.think_triggers(1.0 / 60.0, Vec3::new(1.0e6, 0.0, 0.0));
    world
        .take_event_log()
        .into_iter()
        .filter(|(n, _)| n == "Damaged")
        .collect()
}

#[test]
fn report_damage_arms_a_one_shot_damaged_event() {
    let mut world = GameplayWorld::new();
    let p = spawn(&mut world, &[puppet_at(1, [0.0; 3], 100)])[0];
    // Not armed: a hit sends nothing.
    damage(&mut world, 5.0);
    assert!(damaged_events(&mut world).is_empty());
    // Armed: the next hit that takes health sends one event, then it is disarmed.
    assert_eq!(
        world.action_for_test(e(p), "ReportDamage", &[]),
        ActionOutcome::Done
    );
    damage(&mut world, 5.0);
    assert_eq!(
        damaged_events(&mut world),
        vec![("Damaged".to_string(), Some(p))]
    );
    damage(&mut world, 5.0);
    assert!(damaged_events(&mut world).is_empty(), "one-shot");
}

/// T09-855: the original tells the script before it takes the health off, so the blow that kills
/// is reported and remembered like any other.
#[test]
fn a_killing_blow_is_reported_as_damage_too() {
    let mut world = GameplayWorld::new();
    let p = spawn(&mut world, &[puppet_at(1, [0.0; 3], 100)])[0];
    world.action_for_test(e(p), "ReportDamage", &[]);
    damage(&mut world, 500.0);
    assert_eq!(
        damaged_events(&mut world),
        vec![("Damaged".to_string(), Some(p))]
    );
    assert_eq!(world.puppets[&p].script.last_damage, 500);
}

#[test]
fn report_damage_ignores_a_heal_a_graze_of_nothing_and_an_ignored_hit() {
    let mut world = GameplayWorld::new();
    let p = spawn(&mut world, &[puppet_at(1, [0.0; 3], 100)])[0];
    world.action_for_test(e(p), "ReportDamage", &[]);
    damage(&mut world, 0.0);
    damage(&mut world, -5.0);
    assert!(damaged_events(&mut world).is_empty());
    world.action_for_test(e(p), "BeInvulnerable", &[]);
    damage(&mut world, 10.0);
    assert!(
        damaged_events(&mut world).is_empty(),
        "an invulnerable puppet took nothing"
    );
    world.action_for_test(e(p), "BeInvulnerable", &[MacroValue::Int(0)]);
    damage(&mut world, 10.0);
    assert_eq!(damaged_events(&mut world).len(), 1, "still armed");
}

#[test]
fn report_damage_on_a_static_model_is_recorded_and_other_classes_refuse_it() {
    let mut world = GameplayWorld::new();
    let ents = spawn(
        &mut world,
        &[
            static_model(1, [0.0; 3]),
            locator_at(2, [0.0; 3], NO_TURN, [1.0; 3], false),
        ],
    );
    assert_eq!(
        world.action_for_test(e(ents[0]), "ReportDamage", &[]),
        ActionOutcome::Done
    );
    assert_eq!(world.damage_reports().collect::<Vec<_>>(), vec![ents[0]]);
    assert_eq!(
        world.action_for_test(e(ents[1]), "ReportDamage", &[]),
        ActionOutcome::Unsupported
    );
}

#[test]
fn a_player_takes_be_invulnerable_as_a_puppet_does() {
    let mut world = GameplayWorld::new();
    world.sync_player(0, Vec3::ZERO, true, 100.0);
    assert_eq!(
        world.action_for_test(e(player_entity_id(0)), "BeInvulnerable", &[]),
        ActionOutcome::Done
    );
    assert!(world.player_script_invulnerable(0));
}

// ---- determinism ------------------------------------------------------------------------------

#[test]
fn the_queries_are_deterministic_across_two_fresh_runs() {
    fn run() -> Vec<Option<MacroValue>> {
        let mut world = GameplayWorld::new();
        let ents = spawn(
            &mut world,
            &[
                puppet_at(1, [1.0, 2.0, 3.0], 100),
                puppet_at(2, [4.0, 6.0, 3.0], 40),
            ],
        );
        damage(&mut world, 7.0);
        vec![
            call(&mut world, e(ents[0]), "macGetHealth", &[]),
            call(&mut world, e(ents[1]), "macGetNominalHealth", &[]),
            call(
                &mut world,
                MacroValue::Null,
                "macGetDistance",
                &[e(ents[0]), e(ents[1])],
            ),
            call(
                &mut world,
                MacroValue::Null,
                "macRemoveFromGroup",
                &[group(&ents), e(ents[0])],
            ),
        ]
    }
    assert_eq!(run(), run());
}

#[test]
fn is_inside_probes_a_player_with_the_box_of_its_hull() {
    let mut world = GameplayWorld::new();
    let s = std::f32::consts::FRAC_PI_8;
    let ents = spawn(
        &mut world,
        &[
            // A box whose lowest face is 1 m above the ground.
            locator_at(1, [0.0, 2.0, 0.0], NO_TURN, [2.0; 3], false),
            // A sphere of radius 1 beside the player's feet.
            locator_at(2, [1.4, 0.0, 0.0], NO_TURN, [2.0; 3], true),
            // A thin box turned an eighth of a turn, its corner reaching towards the player.
            locator_at(
                3,
                [1.8, 1.0, 0.0],
                [0.0, s.sin(), 0.0, s.cos()],
                [2.0, 1.0, 2.0],
                false,
            ),
            // Out of reach, over the head.
            locator_at(4, [0.0, 3.5, 0.0], NO_TURN, [2.0; 3], false),
        ],
    );
    let player = world.sync_player(0, Vec3::ZERO, true, 100.0);
    let mut inside = |l: usize| call(&mut world, e(ents[l]), "IsInside", &[e(player)]);
    assert_eq!(inside(0), Some(MacroValue::Bool(true)));
    assert_eq!(inside(1), Some(MacroValue::Bool(true)));
    assert_eq!(inside(2), Some(MacroValue::Bool(true)));
    assert_eq!(inside(3), Some(MacroValue::Bool(false)));
    // The feet alone are in none of the first and the last.
    assert_eq!(world.locator_is_inside(ents[0], Vec3::ZERO), Some(false));
    // Crouched (1.5 m) the player still reaches the first box, from its lowest face at 1 m.
    world.set_player_hull(0, PlayerHull::posed(Vec3::ZERO, true));
    assert_eq!(
        call(&mut world, e(ents[0]), "IsInside", &[e(player)]),
        Some(MacroValue::Bool(true))
    );
}

/// T09-142: a puppet is inside a locator when its hull's box is, not only its placement.
#[test]
fn is_inside_probes_a_puppet_with_its_hull_s_box() {
    let mut world = GameplayWorld::new();
    let ents = spawn(
        &mut world,
        &[
            locator_at(1, [0.0, 3.0, 0.0], NO_TURN, [2.0, 2.0, 2.0], false),
            puppet_at(2, [0.0, 0.0, 0.0], 100),
        ],
    );
    let (volume, puppet) = (ents[0], ents[1]);
    world.puppet_mut(puppet).unwrap().hull = crate::hull::Hull {
        radius: 0.5,
        bottom: 0.0,
        top: 2.5,
        reach: 0.5,
    };
    assert_eq!(
        call(&mut world, e(volume), "IsInside", &[e(puppet)]),
        Some(MacroValue::Bool(true))
    );
    world.puppet_mut(puppet).unwrap().hull.top = 1.5;
    assert_eq!(
        call(&mut world, e(volume), "IsInside", &[e(puppet)]),
        Some(MacroValue::Bool(false))
    );
}

#[test]
fn a_teleported_player_goes_to_the_marker_and_faces_its_way() {
    let mut world = GameplayWorld::new();
    let mut record = static_model(1, [3.0, 4.0, 5.0]);
    // A quarter turn to the left: forward is along -X.
    let half = std::f32::consts::FRAC_PI_4;
    record.placement = Some(Transform::new(
        [0.0, half.sin(), 0.0, half.cos()],
        [3.0, 4.0, 5.0],
    ));
    let report = world.spawn_records(&[record]);
    let marker = report.entities[0].1.unwrap();
    let player = world.sync_player(0, Vec3::ZERO, true, 100.0);
    let done = world.boss_action(&[player], "macTeleport", &[MacroValue::Entity(marker)]);
    assert!(matches!(done, Some(ActionOutcome::Done)));
    let (feet, forward) = world.take_script_teleport().unwrap();
    assert!((feet - Vec3::new(3.0, 4.0, 5.0)).length() < 1e-4);
    assert!((forward - Vec3::NEG_X).length() < 1e-4, "{forward}");
    assert!(world.take_script_teleport().is_none());
}

/// T09-020f: a teleported puppet stands on the marker and faces the marker's way (the
/// Transformer of `6_5_bossarena`, put on the marker of a chapter a restart boots).
#[test]
fn a_teleported_puppet_goes_to_the_marker_and_faces_its_way() {
    let mut world = GameplayWorld::new();
    let mut marker = static_model(1, [3.0, 4.0, 5.0]);
    // A quarter turn to the left: forward is along -X.
    let half = std::f32::consts::FRAC_PI_4;
    marker.placement = Some(Transform::new(
        [0.0, half.sin(), 0.0, half.cos()],
        [3.0, 4.0, 5.0],
    ));
    let report = world.spawn_records(&[marker, puppet_at(2, [0.0, 0.0, 0.0], 100)]);
    let (marker, puppet) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    let done = world.boss_action(&[puppet], "macTeleport", &[MacroValue::Entity(marker)]);
    assert!(matches!(done, Some(ActionOutcome::Done)));
    let p = world.puppet(puppet).unwrap();
    assert!((p.position - Vec3::new(3.0, 4.0, 5.0)).length() < 1e-4);
    let (_, rotation, _) = p.model_transform.to_scale_rotation_translation();
    let forward = rotation * Vec3::NEG_Z;
    assert!((forward - Vec3::NEG_X).length() < 1e-4, "{forward}");
    // `macSetPlacementEntity` moves it and leaves its heading.
    world.boss_action(
        &[puppet],
        "macSetPlacementEntity",
        &[MacroValue::Entity(marker)],
    );
    let (_, again, _) = world
        .puppet(puppet)
        .unwrap()
        .model_transform
        .to_scale_rotation_translation();
    assert!((again * Vec3::NEG_Z - Vec3::NEG_X).length() < 1e-4);
}

#[test]
fn the_picker_of_an_item_is_the_player_who_took_it() {
    let mut world = GameplayWorld::new();
    let item = Record {
        placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
        ..Record::new(1, "STreasureItemSEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("STreasureItemSEntity".into()),
    )
    .member("CEntity", "1", RecordValue::Int(1));
    let report = world.spawn_records(&[item]);
    let item = report.entities[0].1.unwrap();
    let picker =
        |world: &GameplayWorld| world.query_call(&MacroValue::Entity(item), "GetPicker", &[]);
    assert_eq!(picker(&world), Some(MacroValue::Null));
    let mut vitals = crate::player::PlayerVitals::spawn(100.0, 0.0);
    let hull = crate::player_hull::PlayerHull::posed(Vec3::ZERO, false);
    let mut pickups = crate::items::PlayerPickups::new();
    let _ = world.collect_pickups(&hull, &mut vitals, &mut pickups, None);
    assert_eq!(
        picker(&world),
        Some(MacroValue::Entity(player_entity_id(0)))
    );
}

#[test]
fn the_picker_of_an_item_is_the_seat_that_took_it() {
    let mut world = GameplayWorld::new();
    let item = Record {
        placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
        ..Record::new(1, "STreasureItemSEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("STreasureItemSEntity".into()),
    )
    .member("CEntity", "1", RecordValue::Int(1));
    let item = world.spawn_records(&[item]).entities[0].1.unwrap();
    world.set_acting_slot(1);
    let mut vitals = crate::player::PlayerVitals::spawn(100.0, 0.0);
    let hull = crate::player_hull::PlayerHull::posed(Vec3::ZERO, false);
    let mut pickups = crate::items::PlayerPickups::new();
    let _ = world.collect_pickups(&hull, &mut vitals, &mut pickups, None);
    assert_eq!(
        world.query_call(&MacroValue::Entity(item), "GetPicker", &[]),
        Some(MacroValue::Entity(player_entity_id(1)))
    );
}

#[test]
fn a_script_names_the_senses_and_has_a_character_speak() {
    use crate::senses::Sensitivity;
    let mut world = GameplayWorld::new();
    let ids = spawn(&mut world, &[puppet_at(1, [1.0, 0.0, 2.0], 100)]);
    let act = |world: &mut GameplayWorld, name: &str, text: &str| {
        let done = world.boss_action(&ids, name, &[MacroValue::Str(text.into())]);
        assert!(matches!(done, Some(ActionOutcome::Done)));
    };
    let senses = |world: &GameplayWorld| {
        let puppet = world.puppet(ids[0]).unwrap();
        (puppet.senses.sensitivity, puppet.script.deaf)
    };
    act(&mut world, "macSetThreatSensitivity", "Dead horse");
    assert_eq!(senses(&world), (Sensitivity::DeadHorse, true));
    act(&mut world, "macSetThreatSensitivity", "See Through Walls");
    assert_eq!(senses(&world), (Sensitivity::SeeThroughWalls, false));
    act(&mut world, "macSetThreatSensitivity", "Sharp as a knife");
    assert_eq!(senses(&world), (Sensitivity::SeeThroughWalls, false));
    act(&mut world, "PlaySchemeSound", "Panic");
    let said = world.drain_sound_requests();
    assert_eq!(said.len(), 1);
    assert_eq!(
        (said[0].entity, said[0].scheme_id.as_str()),
        (ids[0], "Panic")
    );
    assert_eq!(said[0].position, Vec3::new(1.0, 0.0, 2.0));
}

// ---- ride shots and height (T09-168) -----------------------------------------------------

/// `macSetPrimaryAmmo` and its kin (`docs/re/level-logic-api.md`; `6_5_bossarena` gives each
/// player helicopter six rockets and a 150 m ceiling): what the getters read back, -1 for no
/// limit, and the spending of a shot.
#[test]
fn a_script_sets_a_puppet_s_shots_and_ceiling() {
    let mut world = GameplayWorld::new();
    let p = spawn(&mut world, &[puppet_at(1, [0.0; 3], 100)])[0];
    assert_eq!(
        call(&mut world, e(p), "macGetPrimaryAmmo", &[]),
        Some(MacroValue::Int(-1))
    );
    let six = [MacroValue::Int(6)];
    assert_eq!(
        world.action_for_test(e(p), "macSetPrimaryAmmo", &six),
        crate::macros::ActionOutcome::Done
    );
    assert_eq!(
        world.action_for_test(e(p), "macSetMaxAltitude", &[MacroValue::Int(150)]),
        crate::macros::ActionOutcome::Done
    );
    assert_eq!(
        call(&mut world, e(p), "macGetPrimaryAmmo", &[]),
        Some(MacroValue::Int(6))
    );
    assert_eq!(
        call(&mut world, e(p), "macGetSecondaryAmmo", &[]),
        Some(MacroValue::Int(-1))
    );
    assert_eq!(world.max_altitude(p), Some(150.0));
    for _ in 0..6 {
        assert!(world.spend_ride_ammo(p, 0));
    }
    assert!(!world.spend_ride_ammo(p, 0), "out of shots");
    assert!(world.spend_ride_ammo(p, 1), "no limit");
    assert_eq!(world.ride_ammo(p, 0), Some(0));
}

/// T09-246: the number a script keeps on a player (`SetCustomData`, `GetCustomData`: `5_7_bossarena`'s arrows)
/// starts at 0 and is its own for each entity.
#[test]
fn a_script_keeps_a_number_on_a_player() {
    let mut world = GameplayWorld::new();
    let a = world.sync_player(0, Vec3::ZERO, true, 100.0);
    let b = world.sync_player(1, Vec3::X, true, 100.0);
    assert_eq!(
        call(&mut world, e(a), "GetCustomData", &[]),
        Some(MacroValue::Int(0))
    );
    assert_eq!(
        world.action_for_test(e(a), "SetCustomData", &[MacroValue::Int(3)]),
        crate::macros::ActionOutcome::Done
    );
    assert_eq!(
        call(&mut world, e(a), "GetCustomData", &[]),
        Some(MacroValue::Int(3))
    );
    assert_eq!(
        call(&mut world, e(b), "GetCustomData", &[]),
        Some(MacroValue::Int(0))
    );
}

#[test]
fn a_character_s_play_sound_is_a_voice_where_it_stands() {
    // T09-255: `This.PlaySound(Yoohoo, 1, 1.25, 0.5)` of the waving Simbas of `1_7`.
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_at(1, [3.0, 0.0, 4.0], 100)]);
    let id = report.entities[0].1.unwrap();
    let outcome = world.state_action(
        &[id],
        "PlaySound",
        &[
            MacroValue::Str("Content/Sounds/Yoohoo.wav".into()),
            MacroValue::Int(1),
            MacroValue::Float(1.25),
            MacroValue::Float(0.5),
        ],
    );
    assert!(matches!(outcome, Some(ActionOutcome::Done)));
    let heard = world.take_world_sounds();
    let [
        crate::world_sounds::WorldSound::Voice {
            entity,
            sound,
            position,
            volume,
            pitch,
            variation,
        },
    ] = heard.as_slice()
    else {
        panic!("{heard:?}");
    };
    assert_eq!(*entity, id);
    assert_eq!(world.puppet_voice_place(id), Some((*position, true)));
    assert_eq!(sound, "Content/Sounds/Yoohoo.wav");
    assert!((position - Vec3::new(3.0, 0.0, 4.0)).length() < 1.0e-4);
    assert_eq!((*volume, *pitch, *variation), (1.0, 1.25, 0.5));

    // Left out, the volume and the pitch are 1 and nothing varies; a volume is held to 0..1.
    world.state_action(&[id], "PlaySound", &[sound_of("Crying")]);
    world.state_action(
        &[id],
        "PlaySound",
        &[sound_of("Loud"), MacroValue::Float(7.0)],
    );
    let heard = world.take_world_sounds();
    assert!(matches!(
        &heard[0],
        crate::world_sounds::WorldSound::Voice { volume, pitch, variation, .. }
            if (*volume, *pitch, *variation) == (1.0, 1.0, 0.0)
    ));
    assert!(matches!(
        &heard[1],
        crate::world_sounds::WorldSound::Voice { volume, .. } if *volume == 1.0
    ));
    // Something that is not a character is not this call's business, and no file plays nothing.
    assert!(
        world
            .state_action(&[EntityId::new(500, 0)], "PlaySound", &[sound_of("Nobody")])
            .is_none()
    );
    assert!(matches!(
        world.state_action(&[id], "PlaySound", &[MacroValue::Null]),
        Some(ActionOutcome::Done)
    ));
    assert!(world.take_world_sounds().is_empty());
}

fn sound_of(name: &str) -> MacroValue {
    MacroValue::Str(format!("Content/Sounds/{name}.wav"))
}

// ---- T09-020g: the Pyramid's script calls ----------------------------------------------------

#[test]
fn set_emotion_state_names_the_face_and_anything_else_is_normal() {
    let mut world = GameplayWorld::default();
    let id = spawn(&mut world, &[puppet_at(1, [0.0, 0.0, 0.0], 100)])[0];
    let emotion = |w: &GameplayWorld| w.puppet(id).expect("puppet").actions.status.emotion;
    for (name, want) in [
        ("Frightened", 0),
        ("Brave", 2),
        ("Enrage", 3),
        ("Charge", 4),
        ("Normal", 1),
        ("Frightened", 0),
        ("Sleepy", 1),
    ] {
        world.action_for_test(e(id), "macSetEmotionState", &[MacroValue::Str(name.into())]);
        assert_eq!(emotion(&world), want, "{name}");
    }
}

/// T09-559: `WorldInfo.GetPlayer()` (the stadium timer of `7_5_arenas_lavastadium` kills "the
/// player" with it) names the game's first player, and nobody before there is one.
#[test]
fn get_player_names_the_first_player() {
    let mut world = GameplayWorld::default();
    assert_eq!(
        call(&mut world, MacroValue::Null, "GetPlayer", &[]),
        Some(MacroValue::Null)
    );
    let first = world.sync_player(0, Vec3::ZERO, true, 100.0);
    world.sync_player(1, Vec3::new(5.0, 0.0, 0.0), true, 100.0);
    assert_eq!(
        call(&mut world, MacroValue::Null, "GetPlayer", &[]),
        Some(e(first))
    );
}

#[test]
fn integer_division_and_remainder_are_c_s_and_a_zero_divisor_gives_zero() {
    let mut world = GameplayWorld::default();
    let int = |v: Option<MacroValue>| match v {
        Some(MacroValue::Int(i)) => i,
        other => panic!("{other:?}"),
    };
    let mut op = |name: &str, a: i64, b: i64| {
        int(call(
            &mut world,
            MacroValue::Null,
            name,
            &[MacroValue::Int(a), MacroValue::Int(b)],
        ))
    };
    assert_eq!(op("macModI", 7, 3), 1);
    assert_eq!(op("macModI", -7, 3), -1);
    assert_eq!(op("macDivI", -7, 2), -3);
    assert_eq!(op("macModI", 5, 0), 0);
}

#[test]
fn a_placement_is_built_taken_apart_and_put_on_a_puppet() {
    let mut world = GameplayWorld::default();
    let id = spawn(&mut world, &[puppet_at(1, [1.0, 2.0, 3.0], 100)])[0];
    let at = call(&mut world, e(id), "GetAbsPlacement", &[]).expect("a placement");
    let v = call(&mut world, MacroValue::Null, "macGetV", &[at]).expect("a vector");
    assert_eq!(v, MacroValue::Position([1.0, 2.0, 3.0]));
    let offset = call(
        &mut world,
        MacroValue::Null,
        "macV3f",
        &[
            MacroValue::Float(10.0),
            MacroValue::Int(0),
            MacroValue::Float(375.0),
        ],
    )
    .expect("a vector");
    assert_eq!(offset, MacroValue::Position([10.0, 0.0, 375.0]));
    // A half turn of heading.
    let q = call(
        &mut world,
        MacroValue::Null,
        "macQ",
        &[MacroValue::Int(180), MacroValue::Int(0), MacroValue::Int(0)],
    )
    .expect("a rotation");
    let qv = call(
        &mut world,
        MacroValue::Null,
        "macQV",
        &[q, MacroValue::Position([5.0, 0.0, 7.0])],
    )
    .expect("a placement");
    let MacroValue::Placement { rotation, position } = qv.clone() else {
        panic!("{qv:?}");
    };
    assert_eq!(position, [5.0, 0.0, 7.0]);
    assert!((rotation[1].abs() - 1.0).abs() < 1e-5, "{rotation:?}");
    world.action_for_test(e(id), "macSetPlacement", &[qv]);
    let puppet = world.puppet(id).expect("puppet");
    assert_eq!(puppet.position, Vec3::new(5.0, 0.0, 7.0));
}

// ---- T09-772: players and turrets as the scripts see them -----------------------------------

#[test]
fn a_player_tells_its_first_hurt_after_report_damage_and_its_death() {
    let mut world = GameplayWorld::new();
    let player = world.sync_player(0, Vec3::ZERO, true, 100.0);
    world.set_event_log(true);
    let heard = |world: &mut GameplayWorld| -> Vec<String> {
        world.think_triggers(1.0 / 60.0, Vec3::new(1.0e6, 0.0, 0.0));
        world
            .take_event_log()
            .into_iter()
            .filter(|(n, o)| *o == Some(player) && (n == "Damaged" || n == "Died"))
            .map(|(n, _)| n)
            .collect()
    };
    world.sync_player(0, Vec3::ZERO, true, 90.0);
    assert!(heard(&mut world).is_empty(), "not asked for");
    assert_eq!(
        world.action_for_test(e(player), "ReportDamage", &[]),
        ActionOutcome::Done
    );
    world.sync_player(0, Vec3::ZERO, true, 80.0);
    assert_eq!(heard(&mut world), ["Damaged"]);
    world.sync_player(0, Vec3::ZERO, true, 70.0);
    assert!(heard(&mut world).is_empty(), "one-shot");
    world.sync_player(0, Vec3::ZERO, false, 0.0);
    assert_eq!(heard(&mut world), ["Died"]);
    world.sync_player(0, Vec3::ZERO, false, 0.0);
    assert!(heard(&mut world).is_empty(), "once");
}

#[test]
fn a_dead_turret_is_also_destroyed() {
    let mut world = GameplayWorld::new();
    let turret = Record {
        class: "STurretCharacterEntity".into(),
        ..puppet_at(1, [0.0; 3], 10)
    };
    let ents = spawn(&mut world, &[turret, puppet_at(2, [5.0, 0.0, 0.0], 10)]);
    world.set_event_log(true);
    for &id in &ents {
        world
            .puppet_mut(id)
            .expect("alive")
            .receive_damage(DamageHit {
                impulse: None,
                amount: 1.0e9,
                damage_type: DamageType::Piercing,
                dealer: crate::play::PLAYER_TARGET,
                direction: Vec3::ZERO,
                point: Vec3::ZERO,
            });
    }
    let _ = world.sync_deaths();
    let destroyed: Vec<_> = world
        .take_event_log()
        .into_iter()
        .filter(|(n, _)| n == "Destroyed")
        .map(|(_, o)| o)
        .collect();
    assert_eq!(destroyed, [Some(ents[0])]);
}

#[test]
fn set_text_writes_a_line_with_a_text_effects_configuration_only() {
    let mut world = GameplayWorld::new();
    let entities = spawn(
        &mut world,
        &[
            puppet_at(1, [1.0, 0.0, 2.0], 100),
            Record::new(2, "CTextEffectEntity"),
        ],
    );
    let player = world.sync_player(0, Vec3::ZERO, true, 100.0);
    let config_of = |world: &mut GameplayWorld, target: MacroValue| {
        world.call_macro_for_test(target, "GetTextConfig", &[])
    };
    // Only a text effect entity has a configuration; a variable bound to nothing has none.
    assert_eq!(
        config_of(&mut world, e(entities[0])),
        Some(MacroValue::Null)
    );
    assert_eq!(
        config_of(&mut world, MacroValue::Null),
        Some(MacroValue::Null)
    );
    let config = config_of(&mut world, e(entities[1])).unwrap();
    assert_eq!(config, e(entities[1]));

    for (config, written) in [(MacroValue::Null, 0), (config, 1)] {
        let args = [
            config,
            MacroValue::Str("Round one".into()),
            MacroValue::Int(0),
        ];
        assert_eq!(
            world.action_for_test(e(player), "SetText", &args),
            ActionOutcome::Done
        );
        let lines = world.take_script_messages();
        assert_eq!(lines.len(), written);
        assert!(lines.iter().all(|l| l.text == "Round one"));
    }
}

#[test]
fn an_action_on_a_group_reaches_those_who_are_left() {
    let mut world = GameplayWorld::new();
    let ids = spawn(
        &mut world,
        &[
            puppet_at(1, [1.0, 0.0, 2.0], 100),
            puppet_at(2, [5.0, 0.0, 2.0], 100),
        ],
    );
    world.puppet_mut(ids[0]).unwrap().alive = false;
    world.sync_deaths();
    let health = [MacroValue::Int(40)];
    let done = world.action_for_test(MacroValue::Entities(ids.clone()), "macSetHealth", &health);
    assert_eq!(done, ActionOutcome::Done);
    assert_eq!(world.script_health(ids[1]), Some(40));
    // Nobody left, or nobody in the first place: done as well.
    for nobody in [vec![ids[0]], vec![]] {
        let done = world.action_for_test(MacroValue::Entities(nobody), "macSetHealth", &health);
        assert_eq!(done, ActionOutcome::Done);
    }
}

/// T09-817: a script marks a mini-boss, and a bar stands over its body with its health.
#[test]
fn a_marked_mini_boss_has_a_health_bar_over_it() {
    let mut world = GameplayWorld::new();
    let p = spawn(&mut world, &[puppet_at(1, [1.0, 0.0, 2.0], 100)])[0];
    assert!(world.mini_boss_bars().is_empty());
    assert_eq!(
        world.action_for_test(e(p), "macMarkAsMiniBoss", &[]),
        crate::macros::ActionOutcome::Done
    );
    let bars = world.mini_boss_bars();
    assert_eq!(bars.len(), 1);
    let puppet = world.puppet(p).unwrap();
    assert!(bars[0].centre.y > puppet.position.y);
    assert_eq!(
        (bars[0].width, bars[0].cull, bars[0].ratio),
        (2.0, 1000.0, 1.0)
    );
    assert!(bars[0].in_range(bars[0].centre + Vec3::X * 900.0));
    assert!(!bars[0].in_range(bars[0].centre + Vec3::X * 1100.0));
}
