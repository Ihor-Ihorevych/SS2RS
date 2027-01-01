//! T09-855: states of one player that are saved half way through, loaded into a fresh session of
//! the same level, and played on beside the session that was not saved.

use std::fmt::Write as _;
use std::sync::Arc;

use crate::macros::MacroValue;
use ss2_core::math::Vec3;
use ss2_sim::wld_macro::{
    BoolExpr, EventKind, MacroBlock, MacroFunction, MacroProgram, MacroStatement, ObjExpr,
};
use ss2_sim::{EntityId, Record, RecordValue, Transform};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use crate::damage::{Damage, Dealer};
use crate::play::{PlayInput, PlaySession};
use crate::projectile::DamageType;

const DT: f32 = 1.0 / 60.0;

fn record(id: u32, class: &str, at: Vec3) -> Record {
    Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(id, class)
    }
    .member("CEntityProperties", "4", RecordValue::Text(class.into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

/// The test room with one chapter, an enemy far off and an armour item out of reach.
fn level() -> (PlaySession, Vec<EntityId>) {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    let start = s.scene().start().position;
    let report = s.gameplay.spawn_records(&[
        Record::new(1, "CWorldInfoEntity").member(
            "CWorldInfoEntity",
            "2",
            RecordValue::Ref(Some(10)),
        ),
        record(10, "CChapterInfoEntity", start)
            .member("CChapterInfoEntity", "en_slHealth", RecordValue::Int(100))
            .member("CChapterInfoEntity", "en_slArmor", RecordValue::Int(0))
            .member("CChapterInfoEntity", "2", RecordValue::Ref(Some(11))),
        record(11, "CChapterInfoEntity", start + Vec3::new(3.0, 0.0, 0.0))
            .member("CChapterInfoEntity", "en_slHealth", RecordValue::Int(100))
            .member("CChapterInfoEntity", "en_slArmor", RecordValue::Int(0)),
        record(
            30,
            "SLeggedCharacterEntity",
            start + Vec3::new(-6.0, 0.0, -6.0),
        )
        .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
        .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
        .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1)),
    ]);
    let ids = report.entities.iter().filter_map(|&(_, e)| e).collect();
    (s, ids)
}

/// [`level`] with nobody to hit the player while he waits for a state.
fn quiet() -> (PlaySession, Vec<EntityId>) {
    let (mut s, ids) = level();
    s.gameplay
        .action_for_test(MacroValue::Entity(ids[3]), "macDisableAI", &[]);
    (s, ids)
}

/// What a player sees and hears of the session now.
fn observe(s: &mut PlaySession, ids: &[EntityId]) -> String {
    let mut out = String::new();
    let feet = s.feet();
    let _ = write!(
        out,
        "feet {:.2} {:.2} {:.2} hp {:.0} ar {:.0} air {:?} cold {:.3} deaths {} ch {:?}",
        feet.x,
        feet.y,
        feet.z,
        s.health(),
        s.armor(),
        s.air_bar().map(|a| (a * 100.0).round()),
        s.freezing_ratio(),
        s.deaths(),
        s.gameplay.current_chapter(),
    );
    let _ = write!(
        out,
        " boss {:?} inv {}",
        s.gameplay.boss_bar(),
        s.gameplay.boss_invulnerable()
    );
    for &id in ids {
        if let Some(p) = s.gameplay.puppet(id) {
            let _ = write!(
                out,
                " pup {:.2} {:.2} {:.2}/{:.0} {}",
                p.position.x, p.position.y, p.position.z, p.health, p.alive
            );
        }
    }
    for (id, door) in s.gameplay.doors() {
        let _ = write!(out, " door {id:?} {:?}", door.state);
    }
    for at in s.projectiles().positions() {
        let _ = write!(out, " shot {:.1} {:.1} {:.1}", at.x, at.y, at.z);
    }
    let _ = write!(
        out,
        " done {:?} mini {:?}",
        s.gameplay.named_event_counts().get("Done"),
        s.gameplay.mini_boss_bars()
    );
    let _ = write!(out, " heard {:?}", s.gameplay.take_world_sounds());
    out
}

type Build = fn() -> (PlaySession, Vec<EntityId>);
type Drive = fn(&mut PlaySession, &[EntityId]);

#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    build: Build,
    drive: Drive,
    input: fn() -> PlayInput,
}

#[derive(Clone, Copy, Debug)]
enum Then {
    GoOn,
    Die,
    Restart,
}

fn kill(s: &mut PlaySession) {
    s.apply_damage_to_player(Damage {
        amount: 1.0e6,
        damage_type: DamageType::Unset,
        dealer: Dealer::World,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    });
}

fn run(s: &mut PlaySession, input: &PlayInput, seconds: f32) {
    for _ in 0..(seconds / DT).round() as usize {
        s.update(input, DT);
    }
}

/// The first tick at which the loaded session differs from the one that went on, if any.
fn compare(case: Case, then: Then) -> Option<String> {
    let (mut on, ids) = (case.build)();
    (case.drive)(&mut on, &ids);
    let bytes = on.save_state().expect("encodes");
    let (mut loaded, _) = (case.build)();
    loaded.load_state(&bytes).expect("loads");
    // What had gathered to be heard before the save belongs to neither.
    on.gameplay.take_world_sounds();
    loaded.gameplay.take_world_sounds();
    for s in [&mut on, &mut loaded] {
        match then {
            Then::GoOn => {}
            Then::Die => kill(s),
            Then::Restart => {
                assert!(s.restart_chapter(), "{}", case.name);
            }
        }
    }
    let input = (case.input)();
    for tick in 0..480 {
        on.update(&input, DT);
        loaded.update(&input, DT);
        let (a, b) = (observe(&mut on, &ids), observe(&mut loaded, &ids));
        if a != b {
            return Some(format!(
                "{} {then:?} tick {tick}:\n  on     {a}\n  loaded {b}",
                case.name
            ));
        }
    }
    None
}

fn still() -> PlayInput {
    PlayInput::default()
}

fn forward() -> PlayInput {
    PlayInput {
        movement: Vec3::new(0.0, 0.0, 1.0),
        ..PlayInput::default()
    }
}

fn flood(s: &mut PlaySession, surface: f32) {
    s.gameplay.insert_fluid(
        EntityId::new(9_000, 0),
        crate::fluids::Fluid {
            min: Vec3::new(-100.0, -5.0, -100.0),
            max: Vec3::new(100.0, surface, 100.0),
            density: 1000.0,
            damping: 0.85,
        },
    );
}

fn deep_water() -> (PlaySession, Vec<EntityId>) {
    let (mut s, ids) = quiet();
    flood(&mut s, 4.0);
    (s, ids)
}

fn cold() -> (PlaySession, Vec<EntityId>) {
    let (mut s, ids) = quiet();
    s.gameplay.insert_zone(crate::hazards::Zone {
        min: Vec3::splat(-500.0),
        max: Vec3::splat(500.0),
        to_local: ss2_core::math::Mat4::IDENTITY,
        healing: false,
    });
    (s, ids)
}

/// The level with a door (id 50) far from the player, and a script that says `Done` two seconds
/// after the enemy died.
fn scripted() -> (PlaySession, Vec<EntityId>) {
    let (mut s, mut ids) = level();
    let at = s.scene().start().position + Vec3::new(8.0, 0.0, 8.0);
    let report = s.gameplay.spawn_records(&[record(50, "SDoorEntity", at)]);
    let door = report.entities[0].1.expect("a door");
    let enemy = *ids.last().unwrap();
    ids.push(door);
    let program = Arc::new(MacroProgram {
        functions: vec![MacroFunction {
            name: "Main".into(),
            class: String::new(),
            body: MacroBlock {
                id: 0,
                statements: vec![
                    MacroStatement::Wait(BoolExpr::Event {
                        kind: EventKind::Single,
                        events: vec![(ObjExpr::Var("e".into()), "Died".into())],
                    }),
                    MacroStatement::Wait(BoolExpr::Time(ObjExpr::Float(2.0))),
                    MacroStatement::SendEvent {
                        object: ObjExpr::This,
                        event: "Done".into(),
                    },
                ],
            },
            handlers: vec![],
        }],
    });
    s.gameplay.add_macro_instance(
        door,
        program,
        "Main",
        [("e".to_string(), MacroValue::Entity(enemy))].into(),
    );
    (s, ids)
}

fn open_door(s: &mut PlaySession, ids: &[EntityId], seconds: f32) {
    run(s, &still(), 0.5);
    s.gameplay.door_open(*ids.last().unwrap());
    run(s, &still(), seconds);
}

fn kill_enemy(s: &mut PlaySession, seconds: f32) {
    run(s, &still(), 0.5);
    s.explode_serious_bomb();
    run(s, &still(), seconds);
}

fn thrower() -> (PlaySession, Vec<EntityId>) {
    let (mut s, ids) = quiet();
    s.grenade.data = Some(crate::hand_grenade::tests::retail());
    (s, ids)
}

fn throw(s: &mut PlaySession) {
    let mut ammo = crate::weapon_data::Inventory::new();
    ammo.set_cap(crate::weapon_data::AmmoKind::HandGrenades, 9);
    ammo.add(crate::weapon_data::AmmoKind::HandGrenades, 3);
    assert!(
        s.throw_hand_grenade(&mut ammo, false, &ss2_vfs::MemoryVfs::new())
            .unwrap()
            .is_some()
    );
}

fn boss(s: &mut PlaySession, ids: &[EntityId]) {
    run(s, &still(), 1.0);
    let enemy = MacroValue::Entity(*ids.last().unwrap());
    s.gameplay
        .action_for_test(enemy.clone(), "RegisterBoss", std::slice::from_ref(&enemy));
    s.gameplay.action_for_test(enemy, "BeInvulnerable", &[]);
    run(s, &still(), 0.5);
    assert!(s.gameplay.boss_bar().is_some() && s.gameplay.boss_invulnerable());
}

const CASES: &[Case] = &[
    Case {
        name: "a door opening",
        build: scripted,
        drive: |s, ids| open_door(s, ids, 0.3),
        input: still,
    },
    Case {
        name: "a script that counts seconds",
        build: scripted,
        drive: |s, _| kill_enemy(s, 1.0),
        input: still,
    },
    Case {
        name: "a grenade in the air",
        build: thrower,
        drive: |s, _| {
            run(s, &still(), 0.5);
            throw(s);
            run(s, &still(), 0.3);
            assert!(!s.projectiles().is_empty());
        },
        input: still,
    },
    Case {
        name: "a boss that cannot be hurt",
        build: level,
        drive: boss,
        input: still,
    },
    Case {
        name: "deep water, little air",
        build: deep_water,
        drive: |s, _| {
            run(s, &still(), 58.0);
            assert!(s.air_bar().is_some_and(|a| a < 0.1) && s.health() == 100.0);
        },
        input: still,
    },
    Case {
        name: "drowning",
        build: deep_water,
        drive: |s, _| {
            run(s, &still(), 61.5);
            assert!(s.health() < 100.0 && s.health() > 0.0);
        },
        input: still,
    },
    Case {
        name: "half way to freezing",
        build: cold,
        drive: |s, _| {
            run(s, &still(), 30.0);
            assert!(s.freezing_ratio() > 0.3 && s.freezing_ratio() < 0.7);
        },
        input: forward,
    },
    Case {
        name: "frozen through",
        build: cold,
        drive: |s, _| {
            run(s, &still(), 62.0);
            assert!(s.freezing_ratio() > 0.99 && s.health() > 0.0);
        },
        input: forward,
    },
    Case {
        name: "walking on",
        build: quiet,
        drive: |s, _| run(s, &forward(), 0.4),
        input: forward,
    },
    Case {
        name: "a jump",
        build: quiet,
        drive: |s, _| {
            run(s, &still(), 0.5);
            let jump = PlayInput {
                jump: true,
                ..forward()
            };
            run(s, &jump, 0.2);
        },
        input: forward,
    },
    Case {
        name: "an enemy blown up",
        build: level,
        drive: |s, ids| {
            run(s, &still(), 1.0);
            let _ = ids;
            s.explode_serious_bomb();
        },
        input: still,
    },
    Case {
        name: "an invulnerable enemy",
        build: level,
        drive: |s, ids| {
            run(s, &still(), 1.0);
            let enemy = *ids.last().unwrap();
            s.gameplay
                .action_for_test(MacroValue::Entity(enemy), "BeInvulnerable", &[]);
        },
        input: still,
    },
];

#[test]
fn a_loaded_game_goes_on_as_the_saved_one_would() {
    let mut faults = Vec::new();
    for &case in CASES {
        for then in [Then::GoOn, Then::Die, Then::Restart] {
            faults.extend(compare(case, then));
        }
    }
    assert!(faults.is_empty(), "\n{}", faults.join("\n"));
}

/// Saved at every tick around the enemy's death, the script that waits for it says `Done` once.
#[test]
fn a_wait_for_an_event_in_the_tick_of_the_save_wakes_once() {
    let done = |s: &PlaySession| s.gameplay.named_event_counts().get("Done").copied();
    let (mut on, _) = scripted();
    kill_enemy(&mut on, 0.0);
    for tick in 0..10 {
        let bytes = on.save_state().expect("encodes");
        let (mut loaded, _) = scripted();
        loaded.load_state(&bytes).expect("loads");
        run(&mut loaded, &still(), 8.0);
        assert_eq!(done(&loaded), Some(1), "saved at tick {tick}");
        on.update(&still(), DT);
    }
}

/// The chapter's door and a death in one tick: the dead man comes back to the chapter that began
/// (T09-950; the original saves at every chapter start, dead or alive).
#[test]
fn a_death_in_the_tick_a_chapter_begins_goes_back_to_the_new_one() {
    let (mut s, ids) = level();
    let second = ids[2];
    run(&mut s, &still(), 0.5);
    assert!(s.gameplay.activate_chapter(second));
    kill(&mut s);
    run(&mut s, &still(), 8.0);
    assert!(s.health() > 0.0);
    assert_eq!(s.gameplay.current_chapter(), Some(second));
}

/// The boss's death and the player's own in one tick: the chapter comes back with the boss alive,
/// and no bar of the boss that was is left.
#[test]
fn the_boss_and_the_player_dying_in_one_tick_leaves_the_chapter_as_it_began() {
    let (mut s, ids) = level();
    let enemy = *ids.last().unwrap();
    boss(&mut s, &ids);
    s.gameplay.action_for_test(
        MacroValue::Entity(enemy),
        "BeInvulnerable",
        &[MacroValue::Int(0)],
    );
    s.explode_serious_bomb();
    kill(&mut s);
    run(&mut s, &still(), 8.0);
    assert!(s.health() > 0.0);
    assert!(s.gameplay.puppet(enemy).is_some_and(|p| p.alive));
    assert_eq!(s.gameplay.boss_bar(), None);
    assert!(!s.gameplay.boss_invulnerable());
}

/// A game saved under water and loaded has the diving loop again: a fresh session never heard of
/// the dive.
#[test]
fn a_load_under_water_starts_the_diving_loop_again() {
    use crate::world_sounds::WorldSound;
    let (mut on, _) = deep_water();
    run(&mut on, &still(), 35.0);
    assert!(on.air_bar().is_some(), "under water");
    let bytes = on.save_state().expect("encodes");
    let (mut loaded, _) = deep_water();
    loaded.load_state(&bytes).expect("loads");
    let heard = loaded.gameplay.take_world_sounds();
    assert!(
        heard.contains(&WorldSound::PlayerDiving { on: true }),
        "{heard:?}"
    );
    run(&mut loaded, &still(), 1.0);
    let heard = loaded.gameplay.take_world_sounds();
    assert!(
        !heard.contains(&WorldSound::Player { event: "DiveIn" }),
        "no second splash: {heard:?}"
    );
}

/// Two chapters reached in one tick: the later call is the chapter the player is in, and a death
/// comes back to that one.
#[test]
fn of_two_chapters_reached_in_one_tick_a_death_goes_back_to_the_last() {
    for order in [[1, 2], [2, 1]] {
        let (mut s, ids) = quiet();
        run(&mut s, &still(), 0.5);
        for i in order {
            s.gameplay.activate_chapter(ids[i]);
        }
        run(&mut s, &still(), 0.5);
        let now = s.gameplay.current_chapter();
        kill(&mut s);
        run(&mut s, &still(), 8.0);
        assert!(s.health() > 0.0, "{order:?}");
        assert_eq!(s.gameplay.current_chapter(), now, "{order:?}");
    }
}
