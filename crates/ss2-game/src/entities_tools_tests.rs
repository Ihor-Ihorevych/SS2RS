use std::sync::Arc;

use ss2_core::math::{Quat, Vec3};
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::ticks;
use crate::entities::GameplayWorld;
use crate::hull::{Primitive, part_id};
use crate::macros::{ActionOutcome, MacroValue};
use crate::model_attach::Placement;
use crate::model_clips::{BlastEvent, BlastKind, Clip, ModelClips};
use crate::projectile::{DamageHit, DamageTarget, DamageType};
use crate::puppet_tools::{Loadout, Shield, ToolCreator, ToolSpec, ToolState, test_spec};
use crate::triggers::GameEvent;

const PARAMS: &str = "content/test/simba.ep";
const SHELLS: &str = "Content/SeriousSam2/Databases/Tools/Shells_L.ctl";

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

fn event(
    kind: BlastKind,
    seconds: f32,
    period: f32,
    places: Vec<(String, Placement)>,
) -> BlastEvent {
    BlastEvent {
        first_pass_only: false,
        kind,
        id: String::new(),
        seconds,
        period,
        places,
    }
}

/// The hand of the throw clip at its detach event, in model space.
fn hand() -> Placement {
    Placement::new(Vec3::new(0.3, 1.2, -0.5), Quat::IDENTITY)
}

/// A world with a Simba (its model has a draw clip that grows the tool from 0.1 s for 0.2 s, a
/// throw clip that lets go at 0.1 s and a death clip that throws the tools off at 0.5 s) and a
/// marker to throw at.
fn world() -> (GameplayWorld, EntityId, EntityId) {
    let mut world = GameplayWorld::new();
    let report =
        world.spawn_records(&[puppet_at(1, [0.0, 0.0, 0.0]), puppet_at(2, [8.0, 0.0, 0.0])]);
    let simba = report.entities[0].1.unwrap();
    let marker = report.entities[1].1.unwrap();
    world.puppet_mut(simba).unwrap().params_path = Some(PARAMS.into());
    let clips = ModelClips::with_full_clips([
        Clip {
            name: "Draw".into(),
            seconds: 0.33,
            blasts: vec![event(BlastKind::DrawTool, 0.1, 0.2, Vec::new())],
        },
        Clip {
            name: "Throw".into(),
            seconds: 0.36,
            blasts: vec![event(
                BlastKind::DetachTool,
                0.1,
                0.0,
                vec![("Hands".into(), hand())],
            )],
        },
        Clip {
            name: "Knockdown".into(),
            seconds: 1.5,
            blasts: vec![event(
                BlastKind::DeathTools,
                0.5,
                0.0,
                vec![("Shield".into(), hand()), ("Bat".into(), hand())],
            )],
        },
    ]);
    world.set_puppet_model_clips(PARAMS, Arc::new(clips), 0.2);
    (world, simba, marker)
}

fn shells() -> ToolSpec {
    ToolSpec {
        draw: "Draw".into(),
        throw: "Throw".into(),
        attachment: "Hands".into(),
        ..test_spec(SHELLS, "RightHand")
    }
}

/// Move the macro clock to `seconds` and the tools with it; the named events sent meanwhile.
fn advance(world: &mut GameplayWorld, seconds: f32) -> Vec<String> {
    let tick = ticks(seconds);
    world.anim_advance(tick);
    world.boss_advance(tick);
    world
        .triggers
        .drain()
        .delivered
        .into_iter()
        .filter_map(|e| match e {
            GameEvent::Named { name, .. } => Some(name),
            _ => None,
        })
        .collect()
}

#[test]
fn a_drawn_tool_grows_from_the_clip_s_draw_event_and_then_says_tool_drawn() {
    let (mut world, simba, _) = world();
    world.set_tool_spec(shells());
    assert!(advance(&mut world, 0.0).is_empty());
    let draw = [MacroValue::Str(SHELLS.into())];
    assert_eq!(
        world.boss_action(&[simba], "macDrawTool", &draw),
        Some(ActionOutcome::Done)
    );
    // The draw clip plays over what the Simba plays.
    assert_eq!(world.macro_animations(simba)[0].clip, "Draw");
    // Nothing in the hand before the event, half grown half-way through its period.
    assert!(world.held_tools(simba).is_empty());
    assert!(advance(&mut world, 0.05).is_empty());
    assert!(world.held_tools(simba).is_empty());
    advance(&mut world, 0.2);
    let held = world.held_tools(simba);
    assert_eq!(held.len(), 1);
    assert!((held[0].1 - 0.5).abs() < 0.05, "{held:?}");
    // Grown at 0.3 s: drawn, and the script hears it.
    assert_eq!(advance(&mut world, 0.32), ["ToolDrawn"]);
    assert_eq!(world.held_tools(simba), [(SHELLS.to_string(), 1.0)]);
    // Drawing it again changes nothing and says nothing.
    world.boss_action(&[simba], "macDrawTool", &draw);
    assert!(advance(&mut world, 0.4).is_empty());
}

/// T09-020e: `macStoreTool` puts the tool away (the crossbow turret's arrow once shot), and a
/// later `macDrawTool` draws it again.
#[test]
fn a_stored_tool_leaves_the_hand_and_can_be_drawn_again() {
    let (mut world, simba, _) = world();
    world.set_tool_spec(shells());
    advance(&mut world, 0.0);
    let tool = [MacroValue::Str(SHELLS.into())];
    world.boss_action(&[simba], "macDrawTool", &tool);
    advance(&mut world, 1.0);
    assert_eq!(world.held_tools(simba).len(), 1);
    assert_eq!(
        world.boss_action(&[simba], "macStoreTool", &tool),
        Some(ActionOutcome::Done)
    );
    assert!(world.held_tools(simba).is_empty());
    world.boss_action(&[simba], "macDrawTool", &tool);
    assert_eq!(advance(&mut world, 2.0), ["ToolDrawn"]);
    assert_eq!(world.held_tools(simba).len(), 1);
}

/// T09-020e: a ride's shooting clip sends its script events (`CSamMacroEvent`), at its pace: the
/// crossbow turret's `Fire` sends `ArrowFired`.
#[test]
fn a_ride_s_shooting_clip_sends_its_script_events() {
    let (mut world, simba, _) = world();
    let clips = ModelClips::with_full_clips([Clip {
        name: "Fire".into(),
        seconds: 1.0,
        blasts: vec![BlastEvent {
            first_pass_only: false,
            id: "ArrowFired".into(),
            ..event(BlastKind::Macro, 0.4, 0.0, Vec::new())
        }],
    }]);
    world.set_puppet_model_clips(PARAMS, Arc::new(clips), 0.2);
    advance(&mut world, 0.0);
    // At twice its pace the event comes 0.2 s in.
    world.play_ride_clip(simba, "Fire", 1.0, 2.0, false);
    assert!(advance(&mut world, 0.15).is_empty());
    assert_eq!(advance(&mut world, 0.25), ["ArrowFired"]);
    assert!(advance(&mut world, 1.0).is_empty(), "once a play");
}

#[test]
fn a_thrown_tool_leaves_the_hand_at_the_detach_event_from_where_the_clip_has_the_hand() {
    let (mut world, simba, marker) = world();
    world.set_tool_spec(shells());
    world.set_script_tool(
        SHELLS,
        crate::entities::ThrownTool::Item {
            class: "SShellsItemEntity".into(),
            model: None,
        },
    );
    advance(&mut world, 0.0);
    world.boss_action(&[simba], "macDrawTool", &[MacroValue::Str(SHELLS.into())]);
    advance(&mut world, 1.0);
    let throw = [
        MacroValue::Str(SHELLS.into()),
        MacroValue::Str("ThrowItem".into()),
        MacroValue::Entity(marker),
    ];
    assert_eq!(
        world.boss_action(&[simba], "macThrowToolAtTargetEntity", &throw),
        Some(ActionOutcome::Done)
    );
    assert_eq!(world.macro_animations(simba).last().unwrap().clip, "Throw");
    // Still in the hand until the event.
    assert!(advance(&mut world, 1.05).is_empty());
    assert_eq!(world.held_tools(simba).len(), 1);
    assert!(world.take_tool_throws().is_empty());
    assert_eq!(advance(&mut world, 1.1), ["ToolThrown"]);
    assert!(world.held_tools(simba).is_empty());
    let throws = world.take_tool_throws();
    assert_eq!(throws.len(), 1);
    assert_eq!(throws[0].target, marker);
    assert_eq!(throws[0].description.as_deref(), Some("ThrowItem"));
    let expected = world
        .puppet(simba)
        .unwrap()
        .world_from_model()
        .transform_point3(hand().position);
    assert!((throws[0].origin.unwrap() - expected).length() < 1e-4);
}

#[test]
fn an_item_tool_is_made_with_its_holder_slot_at_the_hand() {
    let (mut world, simba, marker) = world();
    let holder = Vec3::new(0.0, 0.74, 0.0);
    world.set_tool_spec(ToolSpec {
        creator: ToolCreator::Item {
            class: "SShellsItemEntity".into(),
            model: None,
        },
        holder,
        stretch: 1.75,
        ..shells()
    });
    world.set_script_tool(
        SHELLS,
        crate::entities::ThrownTool::Item {
            class: "SShellsItemEntity".into(),
            model: None,
        },
    );
    advance(&mut world, 0.0);
    world.boss_action(&[simba], "macDrawTool", &[MacroValue::Str(SHELLS.into())]);
    advance(&mut world, 1.0);
    let throw = [
        MacroValue::Str(SHELLS.into()),
        MacroValue::Str("ThrowItem".into()),
        MacroValue::Entity(marker),
    ];
    world.boss_action(&[simba], "macThrowToolAtTargetEntity", &throw);
    advance(&mut world, 1.1);
    let throws = world.take_tool_throws();
    assert_eq!(throws.len(), 1);
    let hand = world
        .puppet(simba)
        .unwrap()
        .world_from_model()
        .transform_point3(hand().position);
    assert!((throws[0].origin.unwrap() - (hand - holder * 1.75)).length() < 1e-4);
    // T09-818: the item is made at the tool's size.
    assert!((throws[0].stretch - 1.75).abs() < 1e-6);
    let item = world
        .throw_item("SShellsItemEntity", None, hand, Vec3::ZERO)
        .unwrap();
    world.set_item_stretch(item, throws[0].stretch);
    let drawn = world
        .alive_items()
        .find(|i| i.entity == item)
        .unwrap()
        .drawn_transform();
    assert!((drawn.x_axis.length() - 1.75).abs() < 1e-4, "{drawn:?}");
}

/// A neanderthal: a body capsule and the box of its left hand, the shield on that hand with 40
/// health that becomes 5 s debris, and a club.
fn neanderthal(world: &mut GameplayWorld, id: EntityId) {
    let shield = Arc::new(ToolSpec {
        health: 40,
        thrown_when_owner_dies: true,
        attachment: "Shield".into(),
        creator: ToolCreator::Debris { life: 5.0 },
        model: Some("Shield.mdl".into()),
        launch: ss2_format_rsc::LaunchVelocities {
            min_velocity: 30.0,
            max_velocity: 40.0,
            min_pitch: 75.0,
            max_pitch: 120.0,
            ..test_spec("", "").launch
        },
        ..test_spec(
            "Content/SeriousSam2/Databases/Tools/NeanderthalShield.ctl",
            "LeftHand",
        )
    });
    let club = Arc::new(ToolSpec {
        health: 40,
        thrown_when_owner_dies: true,
        attachment: "Bat".into(),
        creator: ToolCreator::Debris { life: 5.0 },
        model: Some("Bat.mdl".into()),
        ..test_spec(
            "Content/SeriousSam2/Databases/Tools/NeanderthalClub.ctl",
            "RightHand",
        )
    });
    let p = world.puppet_mut(id).unwrap();
    p.solids = vec![
        Primitive {
            kind: 2,
            centre: Vec3::new(0.0, 1.04, 0.0),
            axes: [Vec3::X, Vec3::Y, Vec3::Z],
            size: [0.75, 2.15, 0.75],
            part: part_id("Body"),
        },
        Primitive {
            kind: 1,
            centre: Vec3::new(-0.94, 1.43, -0.13),
            axes: [Vec3::X, Vec3::Y, Vec3::Z],
            size: [0.25, 1.0, 0.5],
            part: part_id("L_Hand"),
        },
    ]
    .into();
    // An enemy: the player's hits reach it (T09-227).
    p.alignment = crate::entities::Alignment::Evil;
    p.tools.loadout = Some(Arc::new(Loadout {
        mounted: vec![shield, club],
        shields: vec![Shield {
            tool: "NeanderthalShield".into(),
            part: part_id("L_Hand"),
        }],
        throws: Vec::new(),
    }));
    p.tools.mount();
}

/// A bullet of `amount` at `at` from the puppet's placement; its health after.
fn hit(world: &mut GameplayWorld, id: EntityId, at: Vec3, amount: f32) -> f32 {
    let p = world.puppet_mut(id).unwrap();
    let point = p.position + at;
    p.receive_damage(DamageHit {
        impulse: None,
        amount,
        damage_type: DamageType::Bullet,
        dealer: crate::play::PLAYER_TARGET,
        direction: Vec3::ZERO,
        point,
    });
    p.health
}

#[test]
fn the_shield_soaks_forty_damage_on_the_left_hand_then_flies_off() {
    let (mut world, id, _) = world();
    neanderthal(&mut world, id);
    advance(&mut world, 0.0);
    // Mounted tools are held at once.
    assert_eq!(world.held_tools(id).len(), 2);
    let on_shield = Vec3::new(-1.06, 1.5, -0.13);
    // A hit on the body is not the shield's.
    assert!(hit(&mut world, id, Vec3::new(0.0, 1.5, 0.37), 10.0) < 100.0);
    let health = world.puppet(id).unwrap().health;
    assert_eq!(hit(&mut world, id, on_shield, 25.0), health);
    assert_eq!(hit(&mut world, id, on_shield, 25.0), health);
    let shield = &world.puppet(id).unwrap().tools.tools[0];
    assert!(matches!(
        shield.state,
        ToolState::ReadyToThrow { target: None, .. }
    ));
    // Without a throw clip it flies off at once, at its random launch, for 5 s.
    advance(&mut world, 0.1);
    let flung = world.take_flung_tools();
    assert_eq!(flung.len(), 1);
    assert_eq!(flung[0].model, "Shield.mdl");
    assert_eq!(flung[0].life, 5.0);
    let speed = flung[0].velocity.length();
    assert!((30.0..=40.0).contains(&speed), "{speed}");
    assert_eq!(world.held_tools(id).len(), 1);
    // The next hit on the hand is the neanderthal's.
    assert!(hit(&mut world, id, on_shield, 25.0) < health);
}

#[test]
fn a_dead_character_s_death_clip_throws_its_tools_off_skipping_the_one_moved_up() {
    let (mut world, id, _) = world();
    neanderthal(&mut world, id);
    advance(&mut world, 0.0);
    world.puppet_mut(id).unwrap().alive = false;
    world.tools_on_death(id, Some("Knockdown"));
    world.sync_deaths();
    // On the body until the event.
    advance(&mut world, 0.4);
    assert_eq!(world.held_tools(id).len(), 2);
    assert!(world.take_flung_tools().is_empty());
    advance(&mut world, 0.6);
    let flung = world.take_flung_tools();
    assert_eq!(flung.len(), 1);
    assert_eq!(flung[0].model, "Shield.mdl");
    // The club took the shield's place and the walk had moved on: it stays on the body.
    let held = world.held_tools(id);
    assert_eq!(held.len(), 1);
    assert!(held[0].0.ends_with("NeanderthalClub.ctl"));
}

#[test]
fn a_body_whose_death_clip_has_no_event_keeps_its_tools() {
    let (mut world, id, _) = world();
    neanderthal(&mut world, id);
    advance(&mut world, 0.0);
    world.puppet_mut(id).unwrap().alive = false;
    world.sync_deaths();
    advance(&mut world, 5.0);
    assert_eq!(world.held_tools(id).len(), 2);
    assert!(world.take_flung_tools().is_empty());
}

#[test]
fn a_thrower_s_own_throw_descriptions_are_used() {
    let (mut world, simba, _) = world();
    let far = crate::entities::ThrowDescription::named(Some("ThrowFar"));
    world.puppet_mut(simba).unwrap().tools.loadout = Some(Arc::new(Loadout {
        throws: vec![("ThrowItem".into(), far)],
        ..Loadout::default()
    }));
    assert_eq!(world.throw_description(simba, Some("throwitem")), far);
    assert_eq!(
        world.throw_description(simba, Some("Nope")),
        crate::entities::ThrowDescription::DEFAULT
    );
}

/// T09-020g: a part that is armour of its own (an empty tool name, the Pyramid's doors) takes no
/// hit; swung away by the face's clip, what is behind it does.
#[test]
fn armour_of_its_own_takes_nothing_until_the_clip_swings_it_away() {
    let (mut world, id, _) = world();
    let p = world.puppet_mut(id).unwrap();
    p.solids = vec![
        Primitive {
            kind: 1,
            centre: Vec3::new(0.0, 1.0, -1.0),
            axes: [Vec3::X, Vec3::Y, Vec3::Z],
            size: [2.0, 2.0, 0.2],
            part: part_id("Door_Left"),
        },
        Primitive {
            kind: 0,
            centre: Vec3::new(0.0, 1.0, 0.0),
            axes: [Vec3::X, Vec3::Y, Vec3::Z],
            size: [1.0, 1.0, 1.0],
            part: part_id("Crystal"),
        },
    ]
    .into();
    p.alignment = crate::entities::Alignment::Evil;
    p.tools.loadout = Some(Arc::new(Loadout {
        mounted: Vec::new(),
        shields: vec![Shield {
            tool: String::new(),
            part: part_id("Door_Left"),
        }],
        throws: Vec::new(),
    }));
    let on_door = Vec3::new(0.0, 1.0, -1.0);
    let health = world.puppet(id).unwrap().health;
    assert_eq!(hit(&mut world, id, on_door, 25.0), health, "the shut door");
    // The door swings four units to the side: the same point is the crystal's now.
    world.puppet_mut(id).unwrap().moved_parts = vec![crate::model_clips::MovedPart {
        part: part_id("Door_Left"),
        moved: ss2_core::math::Mat4::from_translation(Vec3::new(4.0, 0.0, 0.0)),
    }];
    assert!(
        hit(&mut world, id, Vec3::new(0.0, 1.0, -0.45), 25.0) < health,
        "the crystal"
    );
    let after = world.puppet(id).unwrap().health;
    assert_eq!(
        hit(&mut world, id, Vec3::new(4.0, 1.0, -1.0), 25.0),
        after,
        "the open door"
    );
}

/// The moving-animation chooser is told the held tools by name, in the order they were taken:
/// the neanderthal's own walks ask for them.
#[test]
fn the_chooser_is_told_the_held_tools() {
    let (mut world, id, _) = world();
    neanderthal(&mut world, id);
    let wanted = super::super::moving_selector(
        world.puppet(id).unwrap(),
        crate::moving_anim::direction::FORWARD,
        crate::moving_anim::speed::SLOW,
    );
    assert_eq!(wanted.tools, ["NeanderthalShield", "NeanderthalClub"]);
}

/// T09-091: a crouching puppet asks the chooser for the crouch pose; one that walks again stands.
#[test]
fn a_crouching_puppet_asks_for_the_crouch_pose() {
    let (mut world, id, _) = world();
    let ask = |world: &GameplayWorld| {
        super::super::moving_selector(
            world.puppet(id).unwrap(),
            crate::moving_anim::direction::NOT_MOVING,
            crate::moving_anim::speed::IDLE,
        )
        .pose
    };
    assert_eq!(ask(&world), crate::moving_anim::pose::STAND);
    world.puppet_mut(id).unwrap().actions.status.desired_tempo = Some([0.0, -1.0, 0.0]);
    assert_eq!(ask(&world), crate::moving_anim::pose::CROUCH);
}

/// T09-282: what is loaded ahead includes the tools that fly off as pieces or drop as items.
#[test]
fn the_tools_that_fly_off_are_named_for_loading_ahead() {
    let mut world = GameplayWorld::new();
    for (path, creator) in [
        ("shield.ctl", ToolCreator::Debris { life: 5.0 }),
        (
            "gun.ctl",
            ToolCreator::Item {
                class: "Item".into(),
                model: Some("gun_item.mdl".into()),
            },
        ),
        ("bolt.ctl", ToolCreator::Projectile),
    ] {
        world.set_tool_spec(ToolSpec {
            creator,
            model: Some(format!("{path}.mdl")),
            ..test_spec(path, "RightHand")
        });
    }
    let flying = world.flying_models();
    assert_eq!(flying.pieces, ["shield.ctl.mdl".to_string()].into());
    assert_eq!(flying.items, ["gun_item.mdl".to_string()].into());
    assert!(flying.breaking.is_empty());
}

/// T09-270: a body with armour of its own is not hurt by what it dealt itself (the Pyramid's
/// fireballs burst on its own slopes), where another puppet's hit, a script's and the kill
/// sentinel still count.
#[test]
fn a_body_with_armour_of_its_own_is_not_hurt_by_its_own_shots() {
    use crate::projectile::NO_DEALER;
    let (mut world, id, _) = world();
    let p = world.puppet_mut(id).unwrap();
    p.solids = vec![Primitive {
        kind: 1,
        centre: Vec3::new(0.0, 1.0, -1.0),
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        size: [2.0, 2.0, 0.2],
        part: part_id("Door_Left"),
    }]
    .into();
    p.alignment = crate::entities::Alignment::Evil;
    p.tools.loadout = Some(Arc::new(Loadout {
        mounted: Vec::new(),
        shields: vec![Shield {
            tool: String::new(),
            part: part_id("Door_Left"),
        }],
        throws: Vec::new(),
    }));
    let own = p.target_id;
    // The blast's centre is far off every part, so the armour of the part would not stop it.
    let far = p.position + Vec3::new(40.0, 30.0, 40.0);
    let health = p.health;
    let mut blast = |dealer| {
        let p = world.puppet_mut(id).unwrap();
        p.receive_damage(DamageHit {
            impulse: None,
            amount: 50.0,
            damage_type: DamageType::Impact,
            dealer,
            direction: Vec3::ZERO,
            point: far,
        });
        p.health
    };
    assert_eq!(blast(own), health, "its own shot");
    assert!(blast(NO_DEALER) < health, "a script's damage");
}

#[test]
fn a_co_op_player_sees_what_the_host_s_characters_hold() {
    let (mut host, id, _) = world();
    let mut client = host.clone();
    neanderthal(&mut host, id);
    advance(&mut host, 0.0);
    let known = host.puppet(id).unwrap().tools.tools.clone();
    client.add_tool_specs(known.into_iter().map(|t| t.spec));
    let held = |w: &GameplayWorld| w.held_tools(id);
    assert_eq!(held(&host).len(), 2);
    assert!(held(&client).is_empty());
    client.replica_apply(&host.replica_capture());
    assert_eq!(held(&client), held(&host));
    // The dead go on holding it, until it falls.
    host.puppet_mut(id).unwrap().alive = false;
    host.sync_deaths();
    client.replica_apply(&host.replica_capture());
    assert_eq!(held(&client), held(&host));
    assert_eq!(held(&client).len(), 2);
    // A thrown one is gone from the hand.
    let mut net = host.replica_capture();
    net.body_tools.clear();
    client.replica_apply(&net);
    assert!(held(&client).is_empty());
}

/// T09-270: a blast whose centre is off the body meets it by the nearest part, so armour there
/// stops it and another part there does not.
#[test]
fn a_blast_off_the_body_is_stopped_by_the_armour_nearest_to_it() {
    let (mut world, id, _) = world();
    let p = world.puppet_mut(id).unwrap();
    let slab = |z: f32, part| Primitive {
        kind: 1,
        centre: Vec3::new(0.0, 1.0, z),
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        size: [2.0, 2.0, 0.2],
        part,
    };
    p.solids = vec![
        slab(-1.0, part_id("Door_Left")),
        slab(1.0, part_id("Crystal")),
    ]
    .into();
    p.alignment = crate::entities::Alignment::Evil;
    p.tools.loadout = Some(Arc::new(Loadout {
        mounted: Vec::new(),
        shields: vec![Shield {
            tool: String::new(),
            part: part_id("Door_Left"),
        }],
        throws: Vec::new(),
    }));
    let origin = p.position;
    let mut blast = |z: f32| {
        let p = world.puppet_mut(id).unwrap();
        let before = p.health;
        p.receive_damage(DamageHit {
            impulse: None,
            amount: 25.0,
            damage_type: DamageType::Explosion,
            dealer: crate::play::PLAYER_TARGET,
            direction: Vec3::ZERO,
            point: origin + Vec3::new(0.0, 1.0, z),
        });
        before - p.health
    };
    assert_eq!(blast(-6.0), 0.0, "on the door's side");
    assert!(blast(6.0) > 0.0, "on the crystal's side");
}
