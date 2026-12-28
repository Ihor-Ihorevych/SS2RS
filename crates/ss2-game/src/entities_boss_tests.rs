use ss2_core::math::Vec3;
use ss2_format_ep::{ParamMember, ParamObject, ParamValue};
use ss2_format_rsc::{ToolEntityCreator, ToolEntityCreatorKind};
use ss2_sim::{Record, RecordValue, Transform};

use super::{ThrowDescription, ThrownTool, item_class};
use crate::entities::GameplayWorld;
use crate::macros::{ActionOutcome, MacroValue};

const G: f32 = 30.0;

fn puppet_at(id: u32, position: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(position)),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Simba".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(0))
}

/// Where a body launched from `origin` at `velocity` is when it has come `distance` metres
/// across the ground.
fn height_at(origin: Vec3, velocity: Vec3, distance: f32) -> f32 {
    let flat = Vec3::new(velocity.x, 0.0, velocity.z).length();
    let t = distance / flat;
    origin.y + velocity.y * t - 0.5 * G * t * t
}

/// T09-871 gave a swing a script ordered the bones its arm hangs on. A save made before that, while such a blow was
/// still to land, has the blow alone, and is read.
#[test]
fn a_blow_owed_in_an_older_save_is_read() {
    #[derive(serde::Serialize)]
    enum Older {
        Swing(super::ScriptBlow),
    }
    let blow = super::ScriptBlow {
        attacker: ss2_sim::EntityId::from_u64(7),
        damage: 25.0,
        blow: crate::enemy_attacks::Blow::STAND_IN,
    };
    let packed = rmp_serde::to_vec_named(&Older::Swing(blow)).expect("encodes");
    let read = rmp_serde::from_slice::<super::Due>(&packed).expect("an older save is read");
    assert!(matches!(read, super::Due::Swing(b) if b.damage == 25.0));
}

#[test]
fn a_throw_window_the_wrong_way_round_is_no_window() {
    // A mod's parameter file may give a minimum above the maximum (or a NaN): `f32::clamp` would panic on it.
    let mut description = ThrowDescription::named(Some("ThrowItem"));
    description.min_speed = 40.0;
    description.max_speed = 20.0;
    let origin = Vec3::new(0.0, 6.0, 0.0);
    let target = Vec3::new(12.0, 0.0, 0.0);
    assert!(
        description
            .launch_velocity(origin, target, Vec3::ZERO, G)
            .is_finite()
    );
    description.max_speed = f32::NAN;
    assert!(
        description
            .launch_velocity(origin, target, Vec3::ZERO, G)
            .is_finite()
    );
}

#[test]
fn an_item_throw_lands_short_of_the_target_by_the_under_hit() {
    let origin = Vec3::new(0.0, 6.0, 0.0);
    let target = Vec3::new(12.0, 0.0, 0.0);
    let v =
        ThrowDescription::named(Some("ThrowItem")).launch_velocity(origin, target, Vec3::ZERO, G);
    let speed = v.length();
    assert!((10.0..=30.0).contains(&speed), "speed {speed}");
    // From 10 m on the aim is 3 m short along the line to the target.
    let d = target - origin;
    let aim = target - d.normalize() * 3.0;
    let across = Vec3::new(aim.x - origin.x, 0.0, aim.z - origin.z).length();
    assert!((height_at(origin, v, across) - aim.y).abs() < 0.05);
    // At 45 degrees above the line to the target.
    let elevation = (d.y / d.length()).asin();
    let pitch = (v.y / speed).asin();
    assert!((pitch - (elevation + 45f32.to_radians())).abs() < 1e-3);
}

#[test]
fn a_short_item_throw_keeps_the_least_speed() {
    let v = ThrowDescription::named(Some("ThrowItem")).launch_velocity(
        Vec3::ZERO,
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::ZERO,
        G,
    );
    assert!((v.length() - 10.0).abs() < 1e-3);
}

#[test]
fn an_unknown_description_throws_exactly() {
    let origin = Vec3::ZERO;
    let target = Vec3::new(5.0, 0.0, 5.0);
    let v = ThrowDescription::named(Some("Nope")).launch_velocity(origin, target, Vec3::ZERO, G);
    let across = Vec3::new(target.x, 0.0, target.z).length();
    assert!(height_at(origin, v, across).abs() < 0.05);
}

fn creator(properties: &str) -> ToolEntityCreator {
    ToolEntityCreator {
        kind: ToolEntityCreatorKind::BaseItem,
        object: ParamObject {
            class: "CBaseItemToolEntityCreator".into(),
            members: vec![ParamMember {
                owner: "CBaseItemToolEntityCreator".into(),
                name: "bitec_pepBaseItemProperties".into(),
                value: ParamValue::Object(Box::new(ParamObject {
                    class: properties.into(),
                    members: Vec::new(),
                })),
            }],
        },
    }
}

#[test]
fn an_item_creator_names_the_item_class_of_its_properties() {
    assert_eq!(
        item_class(&creator("SShellsItemProperties")).as_deref(),
        Some("SShellsItemEntity")
    );
    assert_eq!(
        item_class(&creator("SDoubleShotgunItemProperties")).as_deref(),
        Some("SDoubleShotgunItemEntity")
    );
    let mut debris = creator("SShellsItemProperties");
    debris.kind = ToolEntityCreatorKind::Debris;
    assert_eq!(item_class(&debris), None);
}

#[test]
fn a_thrown_item_is_made_with_the_tools_model_and_flies() {
    let mut world = GameplayWorld::new();
    let before = world.item_count();
    let id = world
        .throw_item(
            "SHealthItemMEntity",
            Some("Content/SeriousSam2/Models/Items/Health/Medium_Item.mdl"),
            Vec3::new(1.0, 2.0, 3.0),
            Vec3::new(0.0, 5.0, 10.0),
        )
        .expect("an item");
    assert_eq!(world.item_count(), before + 1);
    let item = world.alive_items().find(|i| i.entity == id).unwrap();
    assert_eq!(
        item.model_path.as_deref(),
        Some("Content/SeriousSam2/Models/Items/Health/Medium_Item.mdl")
    );
    assert_eq!(item.position, Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(item.body.velocity(), Vec3::new(0.0, 5.0, 10.0));
    assert!(
        world
            .throw_item("SNotAnItem", None, Vec3::ZERO, Vec3::ZERO)
            .is_none()
    );
    assert_eq!(world.item_count(), before + 1);
}

/// A static world of quadrilaterals, each given as its corners.
fn quads(quads: &[[Vec3; 4]]) -> ss2_physics::query::QueryWorld {
    let corners: Vec<Vec3> = quads.iter().flatten().copied().collect();
    let indices: Vec<u32> = (0..quads.len() as u32)
        .flat_map(|q| [0, 1, 2, 0, 2, 3].map(|i| q * 4 + i))
        .collect();
    let mesh = ss2_physics::spatial::TriMesh::new(&corners, &indices).unwrap();
    let mut world = ss2_physics::query::QueryWorld::new();
    world
        .set_static(
            mesh,
            vec![ss2_physics::query::PhysMaterialId::default(); indices.len() / 3],
        )
        .unwrap();
    world
}

#[test]
fn a_thrown_item_flies_out_from_under_a_low_roof_and_lands() {
    // A floor, and a roof 2 m up over the thrower that ends 1.5 m ahead of it: the whole pickup
    // ball (2 m across, its bottom at the origin) made at 0.5 m would start inside the roof.
    let floor = |x: f32, z: f32| Vec3::new(x, 0.0, z);
    let roof = |x: f32, z: f32| Vec3::new(x, 2.0, z);
    let physics = quads(&[
        [
            floor(-50.0, -50.0),
            floor(-50.0, 50.0),
            floor(50.0, 50.0),
            floor(50.0, -50.0),
        ],
        [
            roof(-3.0, -3.0),
            roof(-3.0, 3.0),
            roof(1.5, 3.0),
            roof(1.5, -3.0),
        ],
    ]);
    let mut world = GameplayWorld::new();
    let id = world
        .throw_item(
            "SShellsItemEntity",
            None,
            Vec3::new(0.0, 0.5, 0.0),
            Vec3::new(10.0, 6.0, 0.0),
        )
        .expect("an item");
    for _ in 0..240 {
        world.step_items(&physics, 1.0 / 60.0);
    }
    let item = world.alive_items().find(|i| i.entity == id).unwrap();
    assert!(item.position.x > 4.0, "{:?}", item.position);
    assert!(item.position.y.abs() < 0.05, "{:?}", item.position);
    assert_eq!(world.moving_item_count(), 0);
}

/// T09-234, the owner's report: the ammunition a Simba throws from the platform of a guard tower
/// of `1_2` stays up there. The Simba's hand is so low that the item is made with its origin on
/// the platform: its ball touched the floor at once and grew back to the whole pickup ball
/// (2 m across) under the tower's eaves, and lodged there. The numbers are the first tower's
/// (the platform, the ground 4 m below, the throw at `FormationMarker001` 9 m away), with the
/// eaves 2.2 m above the platform where the real ones are 2.4 m: the real platform's edge lifts
/// the item 0.24 m at its first touch, which a flat floor does not.
#[test]
fn a_thrown_item_leaves_a_tower_platform_under_low_eaves() {
    let floor = |x: f32, z: f32| Vec3::new(x, 0.0, z);
    let eaves = |x: f32, z: f32| Vec3::new(x, 2.2, z);
    let ground = |x: f32, z: f32| Vec3::new(x, -4.0, z);
    let physics = quads(&[
        [
            floor(-2.0, -2.0),
            floor(-2.0, 2.0),
            floor(2.0, 2.0),
            floor(2.0, -2.0),
        ],
        [
            eaves(-2.2, -2.2),
            eaves(-2.2, 2.2),
            eaves(2.2, 2.2),
            eaves(2.2, -2.2),
        ],
        [
            ground(-50.0, -50.0),
            ground(-50.0, 50.0),
            ground(50.0, 50.0),
            ground(50.0, -50.0),
        ],
    ]);
    let mut world = GameplayWorld::new();
    let id = world
        .throw_item(
            "SShellsItemEntity",
            None,
            Vec3::new(1.0, -0.01, 0.0),
            Vec3::new(-10.75, 4.30, 0.65),
        )
        .expect("an item");
    for _ in 0..240 {
        world.step_items(&physics, 1.0 / 60.0);
    }
    let item = world.alive_items().find(|i| i.entity == id).unwrap();
    assert!(item.position.x < -4.0, "{:?}", item.position);
    assert!((item.position.y + 4.0).abs() < 0.05, "{:?}", item.position);
}

#[test]
fn a_script_throw_of_an_item_tool_is_handed_to_the_session() {
    let mut world = GameplayWorld::new();
    let report =
        world.spawn_records(&[puppet_at(1, [0.0, 0.0, 0.0]), puppet_at(2, [8.0, 0.0, 0.0])]);
    let simba = report.entities[0].1.unwrap();
    let marker = report.entities[1].1.unwrap();
    let path = "Content/SeriousSam2/Databases/Tools/Shells_L.ctl";
    let tool = ThrownTool::Item {
        class: "SShellsItemEntity".into(),
        model: Some("Content/SeriousSam2/Models/Items/Ammo/Shells_Item.mdl".into()),
    };
    world.set_script_tool(path, tool.clone());
    let args = [
        MacroValue::Str(path.into()),
        MacroValue::Str("ThrowItem".into()),
        MacroValue::Entity(marker),
    ];
    assert_eq!(
        world.boss_action(&[simba], "macThrowToolAtTargetEntity", &args),
        Some(ActionOutcome::Done)
    );
    world.boss_advance(u64::MAX);
    let throws = world.take_tool_throws();
    assert_eq!(throws.len(), 1);
    assert_eq!(throws[0].from, simba);
    assert_eq!(throws[0].target, marker);
    assert_eq!(throws[0].what, tool);
    assert_eq!(throws[0].description.as_deref(), Some("ThrowItem"));
    // A tool nobody resolved is refused, as before.
    let unknown = [
        MacroValue::Str("Content/SeriousSam2/Databases/Tools/Nope.ctl".into()),
        MacroValue::Str("ThrowItem".into()),
        MacroValue::Entity(marker),
    ];
    assert_eq!(
        world.boss_action(&[simba], "macThrowToolAtTargetEntity", &unknown),
        Some(ActionOutcome::Unsupported)
    );
}

#[test]
fn the_tools_the_simbas_of_1_2_throw_become_their_items() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    for (tool, class, model) in [
        (
            "Shells_L",
            "SShellsItemEntity",
            "Content/SeriousSam2/Models/Items/Ammo/Shells_Item.mdl",
        ),
        (
            "Health_Medium_L",
            "SHealthItemMEntity",
            "Content/SeriousSam2/Models/Items/Health/Medium_Item.mdl",
        ),
        (
            "NPC_DoubleShotgun_Item",
            "SDoubleShotgunItemEntity",
            "Content/SeriousSam2/Models/Weapons/DoubleShotgun/DoubleShotgun_NPCItem.mdl",
        ),
    ] {
        let path = format!("Content/SeriousSam2/Databases/Tools/{tool}.ctl");
        assert_eq!(
            super::thrown_tool(&vfs, &path),
            Some(ThrownTool::Item {
                class: class.into(),
                model: Some(model.into()),
            }),
            "{tool}"
        );
    }
}

#[test]
fn a_drawn_tool_is_in_the_hand_until_it_is_thrown() {
    let mut world = GameplayWorld::new();
    let report =
        world.spawn_records(&[puppet_at(1, [0.0, 0.0, 0.0]), puppet_at(2, [8.0, 0.0, 0.0])]);
    let simba = report.entities[0].1.unwrap();
    let marker = report.entities[1].1.unwrap();
    let path = "Content/SeriousSam2/Databases/Tools/Health_Medium_L.ctl";
    world.set_script_tool(
        path,
        ThrownTool::Item {
            class: "SHealthItemMEntity".into(),
            model: None,
        },
    );
    world.set_tool_spec(crate::puppet_tools::test_spec(path, "RightHand"));
    let tool = [MacroValue::Str(path.into())];
    assert_eq!(
        world.boss_action(&[simba], "macDrawTool", &tool),
        Some(ActionOutcome::Done)
    );
    // Drawing it again does not give it a second hand.
    world.boss_action(&[simba], "macDrawTool", &tool);
    assert_eq!(world.held_tools(simba), [(path.to_string(), 1.0)]);
    assert!(world.held_tools(marker).is_empty());
    let throw = [
        MacroValue::Str(path.into()),
        MacroValue::Str("ThrowItem".into()),
        MacroValue::Entity(marker),
    ];
    world.boss_action(&[simba], "macThrowToolAtTargetEntity", &throw);
    // Without a throw animation it leaves the hand at once, from where the hand is.
    assert!(world.held_tools(simba).is_empty());
    let throws = world.take_tool_throws();
    assert_eq!(throws[0].tool, path);
    assert!(throws[0].origin.is_some());
}

#[test]
fn drop_dead_of_a_player_is_a_blow_that_nothing_survives() {
    use crate::entities::player_entity_id;
    let mut world = GameplayWorld::new();
    let player = MacroValue::Entity(player_entity_id(0));
    // A script's `macInflictDamage` is the amount it names.
    let outcome = world.action_for_test(player.clone(), "macInflictDamage", &[MacroValue::Int(25)]);
    assert_eq!(outcome, ActionOutcome::Done);
    assert_eq!(world.take_script_player_damage(), vec![25.0]);
    // `DropDead` (the killing fields of `1_4_approachingcity` and `4_3_bone_yard`) is the largest.
    let outcome = world.action_for_test(player, "DropDead", &[]);
    assert_eq!(
        outcome,
        ActionOutcome::Done,
        "no longer an unsupported action"
    );
    assert_eq!(
        world.take_script_player_damage(),
        vec![crate::entities::queries::INSTAKILL_DAMAGE]
    );
}

/// T09-773: a script's `macSetHealth` and `BeInvulnerable` of a player reach the session.
#[test]
fn a_script_sets_a_player_s_health_and_invulnerability() {
    use crate::entities::player_entity_id;
    let mut world = GameplayWorld::new();
    let player = MacroValue::Entity(player_entity_id(0));
    let outcome = world.action_for_test(player.clone(), "macSetHealth", &[MacroValue::Int(60)]);
    assert_eq!(outcome, ActionOutcome::Done);
    assert_eq!(world.take_script_player_health_for(1), None, "another seat");
    assert_eq!(world.take_script_player_health_for(0), Some(60.0));
    assert_eq!(world.take_script_player_health_for(0), None);

    let outcome = world.action_for_test(player.clone(), "BeInvulnerable", &[]);
    assert_eq!(outcome, ActionOutcome::Done);
    assert!(world.player_script_invulnerable(0));
    assert!(!world.player_script_invulnerable(1));
    world.action_for_test(player, "BeInvulnerable", &[MacroValue::Int(0)]);
    assert!(!world.player_script_invulnerable(0));
}

/// T09-259: the blasts of a forced moment's clip are looked up in the attack the puppet ran last,
/// not in whichever attack plays the clip.
#[test]
fn a_moment_s_blasts_are_those_of_the_attack_run_last() {
    use std::sync::Arc;

    use crate::enemy_attacks::{AttackTables, MeleeBlast, MeleeSwing};
    use crate::model_clips::{BlastEvent, BlastKind, ClipAlternative, ClipTable};

    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_at(1, [0.0; 3])]);
    let boss = report.entities[0].1.unwrap();
    let swing = |blast: &str| MeleeSwing {
        animation: format!("{blast}Anim"),
        blasts: vec![MeleeBlast::new(blast, 30.0, 40.0)],
    };
    let table = ClipTable::from_resolved([(
        "LeftSweep".to_string(),
        vec![ClipAlternative {
            weight: 1,
            clip: "Left_Hand_Sweep".into(),
            seconds: Some(2.0),
            blasts: vec![BlastEvent {
                first_pass_only: false,
                kind: BlastKind::Melee,
                id: "Left".into(),
                seconds: 0.5,
                period: 0.0,
                places: Vec::new(),
            }],
        }],
    )]);
    let puppet = world.puppet_mut(boss).unwrap();
    puppet.brain = Some(crate::brain::PuppetBrain {
        def: Arc::new(
            crate::behavior::CompiledBehavior::compile(&crate::behavior::tests::sample_behavior())
                .unwrap(),
        ),
        attacks: AttackTables {
            swings: vec![
                ("LeftMelee".into(), swing("Left")),
                ("RightMelee".into(), swing("Right")),
            ],
            ..AttackTables::default()
        },
    });
    puppet.actions.set_clips(Some(Arc::new(table)));
    for (last, owed) in [(None, 0), (Some("RightMelee"), 0), (Some("LeftMelee"), 1)] {
        if let Some(last) = last {
            world.puppet_mut(boss).unwrap().actions.set_last_melee(last);
        }
        world.land_moment_swing(boss, "Left_Hand_Sweep");
        assert_eq!(world.boss.due.len(), owed, "{last:?}");
    }
}

/// T09-855: `macDisableAI` on an AI already off does nothing more: what it took up since stays.
#[test]
fn disabling_an_ai_that_is_off_forgets_nothing() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_at(1, [0.0; 3])]);
    let id = report.entities[0].1.unwrap();
    world.boss_action(&[id], "macDisableAI", &[]);
    world.puppet_mut(id).unwrap().blackboard.foe = Some(crate::foe::Foe::Player(0));
    world.boss_action(&[id], "macDisableAI", &[]);
    assert!(world.puppet(id).unwrap().blackboard.foe.is_some());
}

/// T09-259: `macNotifyAIEnabled` is owed until the AI is on.
#[test]
fn an_ai_enabled_notice_waits_for_the_ai() {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(&[puppet_at(1, [0.0; 3])]);
    let id = report.entities[0].1.unwrap();
    for name in ["macDisableAI", "macNotifyAIEnabled"] {
        world.boss_action(&[id], name, &[]);
    }
    world.boss_advance(1);
    assert!(world.puppet(id).unwrap().script.notify_ai_enabled);
    world.boss_action(&[id], "macEnableAI", &[]);
    world.boss_advance(2);
    assert!(!world.puppet(id).unwrap().script.notify_ai_enabled);
}

// ---- the moment handlers of the spawners' templates (T09-095) -----------------------------------

/// "Fire one to three shots on the move", as the grunts of `2_1_swamp` have it.
fn shoot_on_the_move() -> ss2_format_cb::MomentHandler {
    use ss2_format_cb::{Action, ActionKind, ActionList, Graph, Moment, ShootAction};
    ss2_format_cb::MomentHandler {
        lists: vec![ActionList {
            moment: Moment::Action,
            actions: vec![Action {
                weight: 1.0,
                term: None,
                weight_over_health: None,
                weight_over_distance: None,
                weight_over_area: None,
                kind: ActionKind::Shoot(Box::new(ShootAction {
                    id: "Shoot".into(),
                    min_shoots: 1,
                    max_shoots: 3,
                    while_moving_over_distance: Some(Graph::Constant(1.0)),
                    while_moving_over_area: None,
                    count_over_distance: None,
                    count_over_area: None,
                })),
            }],
        }],
    }
}

#[test]
fn a_spawners_copy_has_the_moment_handler_of_its_template() {
    use crate::action_select::Moment;
    use crate::brain::{PuppetBrain, handlers, plan};
    use ss2_format_cb::Medium;

    let template = puppet_at(200, [0.0; 3]).member(
        "SLeggedCharacterEntity",
        "en_hmhMomentHandler",
        RecordValue::Ref(Some(300)),
    );
    let mut world = GameplayWorld::new();
    let handler = shoot_on_the_move();
    let plain =
        crate::behavior::CompiledBehavior::compile(&crate::behavior::tests::sample_behavior())
            .unwrap();
    let own = PuppetBrain {
        def: std::sync::Arc::new(plain.with_instance(&handler).unwrap()),
        attacks: crate::enemy_attacks::AttackTables::default(),
    };
    world
        .boss
        .handlers
        .insert(300, std::sync::Arc::new(handler));
    world.set_orders(300, own, None);

    let mut copy = |record: &Record| {
        let id = world.spawn_copy(record, Vec3::ZERO, [0.0, 0.0, 0.0, 1.0]);
        world.puppet(id.unwrap()).unwrap().clone()
    };
    let told = copy(&template);
    assert!(told.script.instance.is_some());
    let brain = told.brain.expect("the template's brain");
    // It is tried first, whether or not a band matches; the behaviour's own stay behind it.
    for distance in [Some(2.0), None] {
        let p = plan(&brain, 0, distance, 8.0, 1.0, 0.0, Medium::Land);
        let own = handlers(&brain, 0, &p).instance.expect("its own handler");
        assert_eq!(own.lists.len(), 1);
        assert_eq!(own.lists[0].moment, Moment::Action);
        assert!(handlers(&brain, 0, &p).behaviour.is_some());
    }
    // A template without one makes ordinary enemies.
    assert!(copy(&puppet_at(201, [0.0; 3])).script.instance.is_none());
}
