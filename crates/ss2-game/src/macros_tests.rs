//! Interpreter tests on hand-built trees: `main-loop.md` test vectors 25-28 (boot once, `Sleep_t`
//! timing, `EnterLatent_t`/`Yield_t`, FIFO ties), handlers on named events, control flow,
//! unsupported-command counting and determinism.

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_sim::wld_macro::{
    BoolExpr, CompareOp, EventKind, MacroBlock, MacroFunction, MacroHandler, MacroProgram,
    MacroStatement, MacroVariant, ObjExpr,
};

use super::*;

fn eid(i: u32) -> EntityId {
    EntityId::new(i, 1)
}

/// Records every host call as text, in order; actions named `Latent*` yield, `Known*` and
/// `Recharge` are done, everything else is unsupported.
#[derive(Default)]
struct Log {
    lines: Vec<String>,
    /// Every `Send`, `(event, object)`, in order.
    sent: Vec<(String, Option<EntityId>)>,
}

impl MacroHost for Log {
    fn action(&mut self, target: &MacroValue, name: &str, _args: &[MacroValue]) -> ActionOutcome {
        self.lines.push(format!("action {name} {target:?}"));
        if name.starts_with("Latent") {
            ActionOutcome::Yield
        } else if name.starts_with("Known") || name == "Recharge" {
            ActionOutcome::Done
        } else {
            ActionOutcome::Unsupported
        }
    }

    fn send_event(&mut self, object: Option<EntityId>, name: &str) {
        self.lines.push(format!("event {name} {object:?}"));
        self.sent.push((name.to_string(), object));
    }

    fn call(&mut self, _t: &MacroValue, name: &str, _a: &[MacroValue]) -> Option<MacroValue> {
        (name == "KnownOne").then_some(MacroValue::Int(1))
    }
}

fn block(statements: Vec<MacroStatement>) -> MacroBlock {
    MacroBlock { id: 0, statements }
}

fn main_fn(statements: Vec<MacroStatement>, handlers: Vec<MacroHandler>) -> Arc<MacroProgram> {
    Arc::new(MacroProgram {
        functions: vec![MacroFunction {
            name: "Main".into(),
            class: String::new(),
            body: block(statements),
            handlers,
        }],
    })
}

fn send(event: &str) -> MacroStatement {
    MacroStatement::SendEvent {
        object: ObjExpr::This,
        event: event.into(),
    }
}

fn wait_secs(s: f64) -> MacroStatement {
    MacroStatement::Wait(BoolExpr::Time(ObjExpr::Float(s)))
}

fn action(object: ObjExpr, name: &str, is_async: bool) -> MacroStatement {
    MacroStatement::Action {
        object,
        name: name.into(),
        args: vec![],
        is_async,
    }
}

fn var(name: &str) -> ObjExpr {
    ObjExpr::Var(name.into())
}

fn event_on(object: &str, name: &str) -> BoolExpr {
    BoolExpr::Event {
        kind: EventKind::Single,
        events: vec![(var(object), name.into())],
    }
}

fn vars(pairs: &[(&str, MacroValue)]) -> BTreeMap<String, MacroValue> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), v.clone()))
        .collect()
}

const HZ: u32 = 60;
const DT: f32 = 1.0 / 60.0;

/// Vector 25: a chapter boot runs each of 10 macro entities' `Main` once, to its first block, in
/// entity order — and nothing ever runs them again on its own.
#[test]
fn boot_runs_every_instance_once_to_its_first_block() {
    let program = main_fn(
        vec![
            send("Started"),
            MacroStatement::Wait(BoolExpr::False),
            send("Never"),
        ],
        vec![],
    );
    let mut rt = MacroRuntime::new(HZ);
    for i in 0..10 {
        rt.add_instance(eid(i), Arc::clone(&program), "Main", BTreeMap::new());
    }
    let mut log = Log::default();
    rt.boot(&mut log);
    let expected: Vec<String> = (0..10)
        .map(|i| format!("event Started {:?}", Some(eid(i))))
        .collect();
    assert_eq!(log.lines, expected);
    rt.boot(&mut log); // a second boot does nothing
    for _ in 0..600 {
        rt.think(DT, &mut log);
    }
    assert_eq!(log.lines.len(), 10, "no per-frame sweep ever re-runs them");
    assert_eq!(rt.thread_count(), 10, "all parked on Wait (False)");
    assert_eq!(rt.queued(), 0, "a parked thread has no think-queue entry");
}

/// Vector 26: `Wait 3 sec` at `Now` = 10 s is due at exactly 13 s (tick 600 + 180 at 60 Hz) and
/// resumes in the first drain at or after it, never earlier.
#[test]
fn a_timed_wait_resumes_exactly_on_its_due_tick() {
    let program = main_fn(vec![wait_secs(3.0), send("Done")], vec![]);
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(eid(1), program, "Main", BTreeMap::new());
    let mut log = Log::default();
    for _ in 0..600 {
        rt.think(DT, &mut log);
    }
    assert_eq!(rt.tick(), 600, "Now = 10 s");
    rt.boot(&mut log);
    assert_eq!(rt.queued(), 1, "Sleep_t re-armed through the think queue");
    while rt.tick() < 779 {
        rt.think(DT, &mut log);
        assert!(log.lines.is_empty(), "early at tick {}", rt.tick());
    }
    rt.think(DT, &mut log);
    assert_eq!(rt.tick(), 780);
    assert_eq!(log.lines, vec![format!("event Done {:?}", Some(eid(1)))]);
}

/// Vector 27: a latent `Action` runs inline (`EnterLatent_t`: no queue entry, the next statement
/// runs in the same call); one that must suspend yields to the **next** tick (`Yield_t`), never
/// the current one; `ActionAsync` never waits.
#[test]
fn latent_actions_run_inline_and_a_suspending_one_yields_one_tick() {
    let program = main_fn(
        vec![
            action(ObjExpr::This, "KnownInline", false),
            send("AfterInline"),
            action(ObjExpr::This, "LatentAsync", true),
            send("AfterAsync"),
            action(ObjExpr::This, "LatentWait", false),
            send("AfterLatent"),
        ],
        vec![],
    );
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(eid(1), program, "Main", BTreeMap::new());
    let mut log = Log::default();
    rt.boot(&mut log);
    assert_eq!(log.lines.len(), 5, "{:?}", log.lines);
    assert!(log.lines[1].starts_with("event AfterInline"));
    assert!(log.lines[3].starts_with("event AfterAsync"));
    assert_eq!(rt.queued(), 1, "only the suspending call made an entry");
    // Draining again at the same tick does not resume it (due = now + 1 tick).
    rt.think(0.0, &mut log);
    assert_eq!(log.lines.len(), 5);
    rt.think(DT, &mut log);
    assert!(log.lines[5].starts_with("event AfterLatent"));
}

/// Vector 28: two threads due at the same tick, one by a timed `Wait` and one by a `Yield_t`
/// scheduled later, resume in scheduling order — not instance order.
#[test]
fn entries_due_at_the_same_tick_resume_in_scheduling_order() {
    // Instance 0 (B): sleeps 59 ticks, then a suspending action yields to tick 60.
    let b = main_fn(
        vec![
            wait_secs(59.0 / 60.0),
            action(ObjExpr::This, "LatentStep", false),
            send("B"),
        ],
        vec![],
    );
    // Instance 1 (A): sleeps to tick 60, scheduled at boot (before B's yield at tick 59).
    let a = main_fn(vec![wait_secs(1.0), send("A")], vec![]);
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(eid(0), b, "Main", BTreeMap::new());
    rt.add_instance(eid(1), a, "Main", BTreeMap::new());
    let mut log = Log::default();
    rt.boot(&mut log);
    for _ in 0..60 {
        rt.think(DT, &mut log);
    }
    let events: Vec<&String> = log
        .lines
        .iter()
        .filter(|l| l.starts_with("event"))
        .collect();
    assert_eq!(events.len(), 2);
    assert!(events[0].starts_with("event A"), "{events:?}");
    assert!(events[1].starts_with("event B"), "{events:?}");
}

/// The spec's own test vector program (`wld-macro.md`, `PlatformControl.mac`): an `every` handler
/// on the detector's `Activated` event plays the mover and recharges the detector, every time;
/// an event on another object does nothing.
#[test]
fn an_every_handler_fires_on_each_matching_event() {
    let detector = eid(7);
    let mover = eid(8);
    let program = main_fn(
        vec![MacroStatement::Wait(BoolExpr::False)],
        vec![MacroHandler {
            id: 65,
            condition: BoolExpr::Every(Box::new(event_on("PlatformDetector", "Activated"))),
            body: block(vec![
                MacroStatement::Action {
                    object: var("PlatformMover"),
                    name: "PlayAnimWait".into(),
                    args: vec![MacroVariant::Str("Default".into())],
                    is_async: false,
                },
                action(var("PlatformDetector"), "Recharge", false),
            ]),
        }],
    );
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        program,
        "Main",
        vars(&[
            ("PlatformDetector", MacroValue::Entity(detector)),
            ("PlatformMover", MacroValue::Entity(mover)),
        ]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    assert!(log.lines.is_empty());
    rt.deliver_event("Activated", Some(eid(99)), &mut log);
    assert!(log.lines.is_empty(), "another object's event");
    for _ in 0..2 {
        rt.deliver_event("Activated", Some(detector), &mut log);
    }
    assert_eq!(
        log.lines,
        vec![
            format!("action PlayAnimWait {:?}", MacroValue::Entity(mover)),
            format!("action Recharge {:?}", MacroValue::Entity(detector)),
            format!("action PlayAnimWait {:?}", MacroValue::Entity(mover)),
            format!("action Recharge {:?}", MacroValue::Entity(detector)),
        ]
    );
    assert_eq!(rt.unsupported().get("Action PlayAnimWait"), Some(&2));
    assert_eq!(
        rt.thread_count(),
        1,
        "handler threads finish; Main stays parked"
    );
}

#[test]
fn a_handler_without_every_fires_once_and_a_condition_wait_wakes_on_its_event() {
    let program = main_fn(
        vec![
            MacroStatement::Wait(event_on("Door", "Opened")),
            send("DoorSeen"),
        ],
        vec![MacroHandler {
            id: 1,
            condition: event_on("Door", "Opened"),
            body: block(vec![send("Handler")]),
        }],
    );
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        program,
        "Main",
        vars(&[("Door", MacroValue::Entity(eid(5)))]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    rt.deliver_event("Opened", Some(eid(5)), &mut log);
    rt.deliver_event("Opened", Some(eid(5)), &mut log);
    let names: Vec<&str> = log
        .lines
        .iter()
        .map(|l| l.split(' ').nth(1).unwrap())
        .collect();
    assert_eq!(names, vec!["DoorSeen", "Handler"]);
    assert_eq!(rt.thread_count(), 0);
}

/// T09-315, `1_2`'s Fight_02: a handler of any kind is polled only while the thread of its
/// function lives. The function waits for the chapter's end; the `On (all killed)` handler that
/// would start the Simba plane's camera must not fire after it, `every` or not.
#[test]
fn a_function_s_handlers_end_with_its_thread_whether_or_not_they_repeat() {
    let program = main_fn(
        vec![MacroStatement::Wait(event_on("Chapter", "Ended"))],
        vec![
            MacroHandler {
                id: 1,
                condition: event_on("Group", "AllKilled"),
                body: block(vec![send("Once")]),
            },
            MacroHandler {
                id: 2,
                condition: BoolExpr::Every(Box::new(event_on("Group", "AllKilled"))),
                body: block(vec![send("Every")]),
            },
        ],
    );
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        program,
        "Main",
        vars(&[
            ("Chapter", MacroValue::Entity(eid(5))),
            ("Group", MacroValue::Entity(eid(6))),
        ]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    rt.deliver_event("Ended", Some(eid(5)), &mut log);
    assert_eq!(rt.thread_count(), 0, "the function ended");
    rt.deliver_event("AllKilled", Some(eid(6)), &mut log);
    assert!(log.lines.is_empty(), "late handlers fired: {:?}", log.lines);
}

#[test]
fn foreach_if_for_and_variables_run() {
    let program = main_fn(
        vec![
            MacroStatement::Foreach {
                var: "M".into(),
                collection: "Group".into(),
                body: block(vec![action(var("M"), "Recharge", false)]),
            },
            MacroStatement::Assign {
                var: "x".into(),
                value: ObjExpr::Call {
                    object: None,
                    name: "KnownOne".into(),
                    args: vec![],
                },
            },
            MacroStatement::If {
                clauses: vec![(
                    BoolExpr::Compare {
                        op: CompareOp::Eq,
                        left: var("x"),
                        right: ObjExpr::Int(2),
                    },
                    block(vec![send("Two")]),
                )],
                otherwise: Some(block(vec![send("NotTwo")])),
            },
            MacroStatement::For {
                init: ObjExpr::Assign {
                    var: "i".into(),
                    value: Box::new(ObjExpr::Int(0)),
                },
                condition: BoolExpr::Compare {
                    op: CompareOp::Lt,
                    left: var("i"),
                    right: ObjExpr::Int(3),
                },
                step: ObjExpr::Assign {
                    var: "i".into(),
                    value: Box::new(ObjExpr::Arith {
                        op: ArithOp::Add,
                        left: Box::new(var("i")),
                        right: Box::new(ObjExpr::Int(1)),
                    }),
                },
                body: block(vec![send("Loop")]),
            },
            action(ObjExpr::This, "SpawnSimple", false),
            MacroStatement::Assign {
                var: "y".into(),
                value: ObjExpr::Call {
                    object: None,
                    name: "GetLastSpawned".into(),
                    args: vec![],
                },
            },
            send("End"),
        ],
        vec![],
    );
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        program,
        "Main",
        vars(&[("Group", MacroValue::Entities(vec![eid(2), eid(3)]))]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    let names: Vec<String> = log
        .lines
        .iter()
        .map(|l| l.split(' ').take(2).collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(
        names,
        vec![
            "action Recharge",
            "action Recharge",
            "event NotTwo",
            "event Loop",
            "event Loop",
            "event Loop",
            "action SpawnSimple",
            "event End"
        ]
    );
    assert_eq!(rt.variable(0, "i"), Some(&MacroValue::Int(3)));
    assert_eq!(rt.variable(0, "y"), Some(&MacroValue::Null));
    assert_eq!(rt.unsupported().get("Action SpawnSimple"), Some(&1));
    assert_eq!(rt.unsupported().get("Call GetLastSpawned"), Some(&1));
    assert_eq!(rt.thread_count(), 0, "Main ran to its end");
}

#[test]
fn run_async_starts_a_function_and_run_waits_for_it() {
    let program = Arc::new(MacroProgram {
        functions: vec![
            MacroFunction {
                name: "Main".into(),
                class: String::new(),
                body: block(vec![
                    MacroStatement::Run {
                        object: ObjExpr::This,
                        function: "Sub".into(),
                        is_async: false,
                    },
                    send("AfterRun"),
                    MacroStatement::Run {
                        object: ObjExpr::This,
                        function: "Missing".into(),
                        is_async: true,
                    },
                ]),
                handlers: vec![],
            },
            MacroFunction {
                name: "Sub".into(),
                class: String::new(),
                body: block(vec![wait_secs(0.5), send("SubDone")]),
                handlers: vec![],
            },
        ],
    });
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(eid(1), program, "Main", BTreeMap::new());
    let mut log = Log::default();
    rt.boot(&mut log);
    assert!(log.lines.is_empty());
    for _ in 0..30 {
        rt.think(DT, &mut log);
    }
    let names: Vec<&str> = log
        .lines
        .iter()
        .map(|l| l.split(' ').nth(1).unwrap())
        .collect();
    assert_eq!(names, vec!["SubDone", "AfterRun"]);
    assert_eq!(
        rt.unsupported()
            .get("RunAsync Missing (no such macro function)"),
        Some(&1)
    );
}

#[test]
fn a_loop_without_a_wait_yields_instead_of_hanging() {
    let program = main_fn(
        vec![MacroStatement::For {
            init: ObjExpr::Int(0),
            condition: BoolExpr::True,
            step: ObjExpr::Int(0),
            body: block(vec![]),
        }],
        vec![],
    );
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(eid(1), program, "Main", BTreeMap::new());
    let mut log = Log::default();
    rt.boot(&mut log);
    assert_eq!(rt.queued(), 1);
    assert!(
        rt.unsupported()
            .contains_key("Loop without a wait (yielded)")
    );
}

#[test]
fn the_same_calls_always_give_the_same_host_calls() {
    fn run() -> (Vec<String>, BTreeMap<String, usize>) {
        let program = main_fn(
            vec![
                send("Start"),
                wait_secs(0.25),
                action(ObjExpr::This, "LatentA", false),
                send("Mid"),
                MacroStatement::Wait(BoolExpr::Counter {
                    count: 3,
                    inner: Box::new(BoolExpr::Time(ObjExpr::Float(0.1))),
                }),
                send("End"),
            ],
            vec![MacroHandler {
                id: 1,
                condition: BoolExpr::Every(Box::new(BoolExpr::Time(ObjExpr::Float(0.2)))),
                body: block(vec![send("Tick"), action(ObjExpr::This, "Unknown", true)]),
            }],
        );
        let mut rt = MacroRuntime::new(HZ);
        for i in 0..3 {
            rt.add_instance(eid(i), Arc::clone(&program), "Main", BTreeMap::new());
        }
        let mut log = Log::default();
        rt.boot(&mut log);
        for i in 0..120 {
            rt.think(if i % 7 == 0 { 0.05 } else { DT }, &mut log);
        }
        (log.lines, rt.unsupported().clone())
    }
    let first = run();
    assert!(first.0.iter().any(|l| l.starts_with("event End")));
    assert_eq!(first, run());
}

// ---- latent actions (T09-073) ---------------------------------------------------------------

/// A host with one latent command, `LatentSlot`, that takes the slot of its target entity and
/// ends it when the runtime's tick reaches `end_at` (recorded per slot) or at `EndSlot`.
#[derive(Default)]
struct SlotHost {
    lines: Vec<String>,
    end_at: BTreeMap<EntityId, u64>,
    plan: Vec<(EntityId, u64)>,
}

impl MacroHost for SlotHost {
    fn action(&mut self, target: &MacroValue, name: &str, _args: &[MacroValue]) -> ActionOutcome {
        self.lines.push(format!("action {name}"));
        match (name, target.entity()) {
            ("LatentSlot", Some(slot)) => {
                if let Some(&(_, at)) = self.plan.iter().find(|(e, _)| *e == slot) {
                    self.end_at.insert(slot, at);
                }
                ActionOutcome::Latent(slot)
            }
            ("EndSlot", Some(slot)) => {
                self.end_at.insert(slot, 0);
                ActionOutcome::Done
            }
            _ => ActionOutcome::Done,
        }
    }

    fn send_event(&mut self, object: Option<EntityId>, name: &str) {
        self.lines.push(format!("event {name} {object:?}"));
    }

    fn call(&mut self, _t: &MacroValue, _n: &str, _a: &[MacroValue]) -> Option<MacroValue> {
        None
    }

    fn advance(&mut self, tick: u64) -> Vec<EntityId> {
        let due: Vec<EntityId> = self
            .end_at
            .iter()
            .filter(|(_, at)| **at <= tick)
            .map(|(&e, _)| e)
            .collect();
        for e in &due {
            self.end_at.remove(e);
        }
        due
    }
}

fn slot_program(is_async: bool) -> Arc<MacroProgram> {
    main_fn(
        vec![
            send("Before"),
            action(ObjExpr::Var("slot".into()), "LatentSlot", is_async),
            send("After"),
        ],
        vec![],
    )
}

fn slot_vars() -> BTreeMap<String, MacroValue> {
    vars(&[("slot", MacroValue::Entity(eid(50)))])
}

#[test]
fn a_latent_action_suspends_the_thread_until_the_host_ends_the_slot() {
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(eid(1), slot_program(false), "Main", slot_vars());
    let mut host = SlotHost {
        plan: vec![(eid(50), 10)],
        ..SlotHost::default()
    };
    rt.boot(&mut host);
    assert_eq!(host.lines.len(), 2, "Before, then the latent action");
    assert_eq!(rt.latent_held(), 1);
    for _ in 0..9 {
        rt.think(DT, &mut host);
    }
    assert!(!host.lines.iter().any(|l| l.contains("After")));
    rt.think(DT, &mut host); // tick 10: the host ends the slot
    assert!(host.lines.last().unwrap().starts_with("event After"));
    assert_eq!(rt.latent_held(), 0);
    assert_eq!(rt.thread_count(), 0);
}

#[test]
fn an_async_latent_action_does_not_suspend_the_caller() {
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(eid(1), slot_program(true), "Main", slot_vars());
    let mut host = SlotHost::default();
    rt.boot(&mut host);
    assert!(host.lines.last().unwrap().starts_with("event After"));
    assert_eq!(
        rt.latent_held(),
        1,
        "the hidden thread still holds the slot"
    );
}

// ---- T09-863: a block inside a function with handlers of its own ----------------------------

/// `{ LatentSlot } On (0.5 sec) do { EndSlot … TimedOut }`, then `After`: what `2_6_bossarena`
/// does with its boss's way to a flower.
fn walk_with_a_time_limit() -> Arc<MacroProgram> {
    let slot = || ObjExpr::Var("slot".into());
    main_fn(
        vec![
            MacroStatement::HandledBlock {
                body: block(vec![action(slot(), "LatentSlot", false)]),
                handlers: vec![on(
                    BoolExpr::Time(ObjExpr::Float(0.5)),
                    vec![
                        action(slot(), "EndSlot", false),
                        MacroStatement::Block(block(vec![wait_secs(0.1), send("TimedOut")])),
                    ],
                )],
            },
            send("After"),
            wait_secs(2.0),
        ],
        vec![],
    )
}

/// The boss who does not reach the flower within the time is let go: the handler of the block ends
/// the wait inside it, which nothing else would.
#[test]
fn a_block_s_own_handler_ends_the_wait_inside_the_block() {
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(eid(1), walk_with_a_time_limit(), "Main", slot_vars());
    let mut host = SlotHost::default();
    rt.boot(&mut host);
    let heard = |host: &SlotHost, name: &str| host.lines.iter().any(|l| l.contains(name));
    for _ in 0..HZ / 2 - 1 {
        rt.think(DT, &mut host);
    }
    assert!(!heard(&host, "After"), "{:?}", host.lines);
    for _ in 0..2 {
        rt.think(DT, &mut host);
    }
    assert!(heard(&host, "After"), "{:?}", host.lines);
    assert!(!heard(&host, "TimedOut"), "the handler is its own thread");
    for _ in 0..HZ / 5 {
        rt.think(DT, &mut host);
    }
    assert!(heard(&host, "TimedOut"), "and runs to its end");
}

/// The boss who is there in time is not sent anywhere afterwards: the handler ends with its block.
#[test]
fn a_block_s_own_handler_is_not_heard_after_the_block() {
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(eid(1), walk_with_a_time_limit(), "Main", slot_vars());
    let mut host = SlotHost {
        plan: vec![(eid(50), 10)],
        ..SlotHost::default()
    };
    rt.boot(&mut host);
    for _ in 0..HZ {
        rt.think(DT, &mut host);
    }
    assert!(host.lines.iter().any(|l| l.contains("After")));
    assert!(
        !host.lines.iter().any(|l| l.contains("EndSlot")),
        "{:?}",
        host.lines
    );
}

/// The caller of the phone booth in `7_6_city_part_iii` hangs up when the camera is over; what the
/// function's own handlers do is not touched, and `Break` leaves the block too.
#[test]
fn a_block_s_handlers_hear_events_inside_it_and_end_with_a_break() {
    let program = main_fn(
        vec![
            count_loop(
                3,
                vec![MacroStatement::HandledBlock {
                    body: block(vec![wait_secs(0.5), MacroStatement::Break]),
                    handlers: vec![on(
                        BoolExpr::Every(Box::new(event_on("Boss", "Go"))),
                        vec![send("Inner")],
                    )],
                }],
            ),
            MacroStatement::Wait(BoolExpr::False),
        ],
        vec![on(
            BoolExpr::Every(Box::new(event_on("Boss", "Go"))),
            vec![send("Outer")],
        )],
    );
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        program,
        "Main",
        vars(&[("Boss", MacroValue::Entity(eid(2)))]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    rt.deliver_event("Go", Some(eid(2)), &mut log);
    rt.deliver_event("Go", Some(eid(2)), &mut log);
    assert_eq!(event_names(&log), ["Outer", "Inner", "Outer", "Inner"]);
    for _ in 0..HZ {
        rt.think(DT, &mut log);
    }
    log.lines.clear();
    log.sent.clear();
    rt.deliver_event("Go", Some(eid(2)), &mut log);
    assert_eq!(event_names(&log), ["Outer"], "the block is over");
}

#[test]
fn beginning_a_latent_slot_ends_whoever_held_it_before() {
    // Two instances call the same slot: the second `BeginLatent` wakes the first caller at once.
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(eid(1), slot_program(false), "Main", slot_vars());
    rt.add_instance(eid(2), slot_program(false), "Main", slot_vars());
    let mut host = SlotHost::default();
    rt.boot(&mut host);
    let afters = |h: &SlotHost| h.lines.iter().filter(|l| l.contains("After")).count();
    assert_eq!(
        afters(&host),
        1,
        "the first caller resumed, the second waits"
    );
    assert_eq!(rt.latent_held(), 1);
    rt.end_latent(eid(50));
    rt.think(DT, &mut host);
    assert_eq!(afters(&host), 2);
}

#[test]
fn a_killed_thread_gives_its_latent_slot_up() {
    let program = main_fn(
        vec![
            MacroStatement::Run {
                object: ObjExpr::This,
                function: "Child".into(),
                is_async: true,
            },
            wait_secs(0.1),
            MacroStatement::ExitAllThreads,
        ],
        vec![],
    );
    let mut with_child = (*program).clone();
    with_child.functions.push(MacroFunction {
        name: "Child".into(),
        class: String::new(),
        body: block(vec![action(
            ObjExpr::Var("slot".into()),
            "LatentSlot",
            false,
        )]),
        handlers: vec![],
    });
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(eid(1), Arc::new(with_child), "Main", slot_vars());
    let mut host = SlotHost::default();
    rt.boot(&mut host);
    assert_eq!(rt.latent_held(), 1);
    for _ in 0..10 {
        rt.think(DT, &mut host);
    }
    assert_eq!(rt.thread_count(), 0);
    assert_eq!(rt.latent_held(), 0);
}

/// T09-027a: `event all(Group.AllKilled)` waits for every member of the group (`1_1_jungle`'s
/// dropship fight), `event(Group.AllKilled)` for any one of them.
#[test]
fn event_all_on_a_group_waits_for_every_member() {
    let (a, b, c) = (eid(7), eid(8), eid(9));
    let on_group = |kind| BoolExpr::Event {
        kind,
        events: vec![(var("Group"), "AllKilled".into())],
    };
    let handler = |kind, event: &str| MacroHandler {
        id: 65,
        condition: on_group(kind),
        body: block(vec![send(event)]),
    };
    let program = main_fn(
        vec![MacroStatement::Wait(BoolExpr::False)],
        vec![
            handler(EventKind::All, "All"),
            handler(EventKind::Single, "One"),
        ],
    );
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        program,
        "Main",
        vars(&[("Group", MacroValue::Entities(vec![a, b, c]))]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    rt.deliver_event("AllKilled", Some(a), &mut log);
    assert_eq!(log.lines, vec![format!("event One {:?}", Some(eid(1)))]);
    rt.deliver_event("AllKilled", Some(a), &mut log);
    rt.deliver_event("AllKilled", Some(c), &mut log);
    assert_eq!(log.lines.len(), 1, "one member is still alive");
    rt.deliver_event("AllKilled", Some(b), &mut log);
    assert_eq!(
        log.lines.last(),
        Some(&format!("event All {:?}", Some(eid(1))))
    );
}

/// T09-020b: what `2_6_bossarena`'s recharge needs. A function run on another object reads the
/// caller's variables as they are at the call, its repeating handler ends with it, and a wait
/// of no length still yields.
fn assign(name: &str, value: ObjExpr) -> MacroStatement {
    MacroStatement::Assign {
        var: name.into(),
        value,
    }
}

fn global_var(name: &str) -> MacroStatement {
    MacroStatement::VarHint {
        name: name.into(),
        ty: "INDEX".into(),
        global: true,
    }
}

fn if_eq(name: &str, value: i64, then: MacroStatement) -> MacroStatement {
    MacroStatement::If {
        clauses: vec![(
            BoolExpr::Compare {
                op: CompareOp::Eq,
                left: var(name),
                right: ObjExpr::Int(value),
            },
            block(vec![then]),
        )],
        otherwise: None,
    }
}

/// `for (i=0; i<n; i=i+1) {body}`.
fn count_loop(n: i64, body: Vec<MacroStatement>) -> MacroStatement {
    MacroStatement::For {
        init: ObjExpr::Assign {
            var: "i".into(),
            value: Box::new(ObjExpr::Int(0)),
        },
        condition: BoolExpr::Compare {
            op: CompareOp::Lt,
            left: var("i"),
            right: ObjExpr::Int(n),
        },
        step: ObjExpr::Assign {
            var: "i".into(),
            value: Box::new(ObjExpr::Arith {
                op: ArithOp::Add,
                left: Box::new(var("i")),
                right: Box::new(ObjExpr::Int(1)),
            }),
        },
        body: block(body),
    }
}

fn event_names(log: &Log) -> Vec<&str> {
    log.lines
        .iter()
        .map(|l| l.split(' ').nth(1).unwrap())
        .collect()
}

/// T09-265: `Run Flower.Control` is one more thread of the caller's instance with `This` = the
/// flower. It shares the instance's variables (a `global var`) both ways, not the caller
/// thread's own, and the handlers of the run end with it.
#[test]
fn a_run_on_another_object_shares_the_instance_variables_and_its_handlers_end_with_it() {
    let function = |name: &str, body, handlers| MacroFunction {
        name: name.into(),
        class: String::new(),
        body: block(body),
        handlers,
    };
    let program = Arc::new(MacroProgram {
        functions: vec![
            function(
                "Main",
                vec![
                    global_var("Chosen"),
                    assign("Chosen", ObjExpr::Int(7)),
                    assign("Mine", ObjExpr::Int(3)),
                    MacroStatement::Run {
                        object: var("Flower"),
                        function: "Control".into(),
                        is_async: false,
                    },
                    if_eq("Chosen", 8, send("SawItsAssignment")),
                    send("Over"),
                    MacroStatement::Wait(BoolExpr::False),
                ],
                vec![],
            ),
            function(
                "Control",
                vec![
                    if_eq("Chosen", 7, send("SeesTheGlobal")),
                    if_eq("Mine", 3, send("SeesTheCallersOwn")),
                    assign("Chosen", ObjExpr::Int(8)),
                    send("OnThis"),
                    wait_secs(0.0),
                    wait_secs(0.2),
                ],
                vec![MacroHandler {
                    id: 0,
                    condition: BoolExpr::Every(Box::new(BoolExpr::True)),
                    body: block(vec![send("Tick")]),
                }],
            ),
        ],
    });
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        program,
        "Main",
        vars(&[("Flower", MacroValue::Entity(eid(2)))]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    for _ in 0..60 {
        rt.think(DT, &mut log);
    }
    assert_eq!(rt.instance_count(), 1, "no instance is made for the flower");
    assert_eq!(rt.variable(0, "Chosen"), Some(&MacroValue::Int(8)));
    assert!(
        log.lines
            .contains(&format!("event OnThis {:?}", Some(eid(2)))),
        "This of the run is the flower: {:?}",
        log.lines
    );
    let names = event_names(&log);
    assert!(names.contains(&"SeesTheGlobal"));
    assert!(!names.contains(&"SeesTheCallersOwn"));
    assert!(names.contains(&"SawItsAssignment"));
    let over = names.iter().position(|&n| n == "Over").expect("it ends");
    assert!(names[..over].contains(&"Tick"), "the handler ran meanwhile");
    assert!(
        names[over + 1..].len() <= 1,
        "and stopped with the function: {names:?}"
    );
}

/// `Run Group.Function` of a group starts the function once for each member, with `This` = the
/// member (the original's run statement walks the handles of an array); a run of a function the
/// program does not have starts nothing, is counted and the statement is over (T09-600).
#[test]
fn a_run_on_a_group_starts_the_function_for_each_member() {
    let function = |name: &str, body| MacroFunction {
        name: name.into(),
        class: String::new(),
        body: block(body),
        handlers: vec![],
    };
    let program = Arc::new(MacroProgram {
        functions: vec![
            function(
                "Main",
                vec![
                    MacroStatement::Run {
                        object: var("Group"),
                        function: "Behavior".into(),
                        is_async: false,
                    },
                    MacroStatement::Run {
                        object: var("Group"),
                        function: "Missing".into(),
                        is_async: false,
                    },
                    send("Over"),
                    MacroStatement::Wait(BoolExpr::False),
                ],
            ),
            function("Behavior", vec![send("Ran"), wait_secs(0.1)]),
        ],
    });
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        program,
        "Main",
        vars(&[("Group", MacroValue::Entities(vec![eid(2), eid(3)]))]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    for _ in 0..60 {
        rt.think(DT, &mut log);
    }
    for member in [eid(2), eid(3)] {
        assert!(
            log.lines.contains(&format!("event Ran {:?}", Some(member))),
            "{:?}",
            log.lines
        );
    }
    assert!(event_names(&log).contains(&"Over"), "{:?}", log.lines);
    assert_eq!(
        rt.unsupported().get("Run Missing (no such macro function)"),
        Some(&1)
    );
}

/// T09-265, `4_4_bossarena`'s `VulnerabilityControl`: `Main` loops on `i` and a handler counts
/// its own `i` up to 100; the handler's counter is its thread's own, so `Main` goes on looping.
#[test]
fn two_threads_count_the_same_loop_variable_apart() {
    let program = main_fn(
        vec![MacroStatement::For {
            init: ObjExpr::Assign {
                var: "i".into(),
                value: Box::new(ObjExpr::Int(0)),
            },
            condition: BoolExpr::Compare {
                op: CompareOp::Lt,
                left: var("i"),
                right: ObjExpr::Int(1),
            },
            step: ObjExpr::Assign {
                var: "i".into(),
                value: Box::new(var("i")),
            },
            body: block(vec![wait_secs(0.1), send("MainLoop")]),
        }],
        vec![MacroHandler {
            id: 0,
            condition: event_on("Boss", "Invulnerable"),
            body: block(vec![
                count_loop(100, vec![wait_secs(0.05)]),
                send("Counted"),
            ]),
        }],
    );
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        program,
        "Main",
        vars(&[("Boss", MacroValue::Entity(eid(2)))]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    rt.deliver_event("Invulnerable", Some(eid(2)), &mut log);
    for _ in 0..(10 * 60) {
        rt.think(DT, &mut log);
    }
    let names = event_names(&log);
    let counted = names.iter().position(|&n| n == "Counted").expect("counted");
    assert!(
        names[counted..].contains(&"MainLoop"),
        "Main still loops after the handler counted: {names:?}"
    );
    assert!(names.iter().filter(|&&n| n == "MainLoop").count() > 80);
}

/// T09-265: a name a thread assigns is its own unless the instance has it (a binding or a
/// `global var`); `global var` sets it to void each time it runs.
#[test]
fn a_handler_sees_the_instance_variables_but_not_main_s_own() {
    let program = main_fn(
        vec![
            assign("Own", ObjExpr::Int(1)),
            global_var("Shared"),
            assign("Shared", ObjExpr::Int(1)),
            assign("Bound", ObjExpr::Int(1)),
            MacroStatement::Wait(BoolExpr::False),
        ],
        vec![MacroHandler {
            id: 0,
            condition: event_on("Boss", "Go"),
            body: block(vec![
                if_eq("Own", 1, send("SeesOwn")),
                if_eq("Shared", 1, send("SeesShared")),
                if_eq("Bound", 1, send("SeesBound")),
                global_var("Shared"),
                MacroStatement::If {
                    clauses: vec![(
                        BoolExpr::Compare {
                            op: CompareOp::Eq,
                            left: var("Shared"),
                            right: ObjExpr::Null,
                        },
                        block(vec![send("Void")]),
                    )],
                    otherwise: None,
                },
            ]),
        }],
    );
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        program,
        "Main",
        vars(&[
            ("Boss", MacroValue::Entity(eid(2))),
            ("Bound", MacroValue::Int(0)),
        ]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    rt.deliver_event("Go", Some(eid(2)), &mut log);
    let names = event_names(&log);
    assert_eq!(names, vec!["SeesShared", "SeesBound", "Void"]);
    assert_eq!(rt.variable(0, "Bound"), Some(&MacroValue::Int(1)));
}

/// A script's seconds are the same at any frame rate: the app passes each frame's own length.
#[test]
fn a_timed_wait_takes_as_long_at_any_frame_rate() {
    for fps in [30u16, 60, 75, 100, 144, 240, 1000] {
        let mut rt = MacroRuntime::new(HZ);
        rt.add_instance(
            eid(1),
            main_fn(vec![wait_secs(2.0), send("Late")], vec![]),
            "Main",
            BTreeMap::new(),
        );
        let mut log = Log::default();
        rt.boot(&mut log);
        let dt = 1.0 / f32::from(fps);
        let mut frames = 0u32;
        while log.lines.is_empty() && frames < 10_000 {
            rt.think(dt, &mut log);
            frames += 1;
        }
        let seconds = frames as f32 * dt;
        assert!((1.9..=2.1).contains(&seconds), "{fps} fps: {seconds} s");
    }
}

/// A host where entity 7 is a one-shot detector that has already reported, while `spent`.
struct SpentArea {
    log: Log,
    spent: bool,
}

impl MacroHost for SpentArea {
    fn action(&mut self, target: &MacroValue, name: &str, args: &[MacroValue]) -> ActionOutcome {
        self.log.action(target, name, args)
    }

    fn send_event(&mut self, object: Option<EntityId>, name: &str) {
        self.log.send_event(object, name);
    }

    fn call(&mut self, t: &MacroValue, name: &str, a: &[MacroValue]) -> Option<MacroValue> {
        self.log.call(t, name, a)
    }

    fn never_raises_again(&mut self, object: EntityId, event: &str) -> bool {
        self.spent && object == eid(7) && event == "Activated"
    }
}

#[test]
fn a_wait_for_all_does_not_wait_for_a_detector_that_is_spent() {
    let (area, spawner) = (eid(7), eid(8));
    let both = BoolExpr::Event {
        kind: EventKind::All,
        events: vec![
            (var("Spawner"), "AllKilled".into()),
            (var("Area"), "Activated".into()),
        ],
    };
    let run = |spent: bool| {
        let program = main_fn(
            vec![MacroStatement::Wait(both.clone()), send("Done")],
            vec![],
        );
        let mut rt = MacroRuntime::new(HZ);
        rt.add_instance(
            eid(1),
            program,
            "Main",
            vars(&[
                ("Area", MacroValue::Entity(area)),
                ("Spawner", MacroValue::Entity(spawner)),
            ]),
        );
        let mut host = SpentArea {
            log: Log::default(),
            spent,
        };
        rt.boot(&mut host);
        rt.deliver_event("AllKilled", Some(spawner), &mut host);
        host.log.lines.len()
    };
    assert_eq!(run(true), 1);
    // Armed (or recharged since): the detector has yet to report.
    assert_eq!(run(false), 0);
}

/// T09-256: a call on a group answers nothing and never reaches the host (the original's call
/// evaluation takes one object only), where the same call on one entity is answered.
#[test]
fn a_call_on_a_group_answers_nothing() {
    let call_on = |object: &str| ObjExpr::Call {
        object: Some(Box::new(var(object))),
        name: "KnownOne".into(),
        args: vec![],
    };
    let program = main_fn(
        vec![
            MacroStatement::Assign {
                var: "one".into(),
                value: call_on("Single"),
            },
            MacroStatement::Assign {
                var: "many".into(),
                value: call_on("Group"),
            },
            MacroStatement::If {
                clauses: vec![(
                    BoolExpr::Compare {
                        op: CompareOp::Eq,
                        left: var("one"),
                        right: ObjExpr::Int(1),
                    },
                    block(vec![send("OneAnswered")]),
                )],
                otherwise: None,
            },
            MacroStatement::If {
                clauses: vec![(
                    BoolExpr::Compare {
                        op: CompareOp::Eq,
                        left: var("many"),
                        right: ObjExpr::Int(1),
                    },
                    block(vec![send("GroupAnswered")]),
                )],
                otherwise: Some(block(vec![send("GroupSilent")])),
            },
        ],
        vec![],
    );
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        program,
        "Main",
        vars(&[
            ("Single", MacroValue::Entity(eid(2))),
            ("Group", MacroValue::Entities(vec![eid(2), eid(3)])),
        ]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    let names: Vec<&str> = log
        .lines
        .iter()
        .map(|l| l.split(' ').nth(1).unwrap())
        .collect();
    assert_eq!(names, vec!["OneAnswered", "GroupSilent"]);
    assert_eq!(rt.group_calls().get("KnownOne"), Some(&1));
    assert!(
        rt.unsupported().is_empty(),
        "it is not a gap: {:?}",
        rt.unsupported()
    );
}

/// A host where entity 4 has been destroyed.
struct Destroyed(Log);

impl MacroHost for Destroyed {
    fn action(&mut self, target: &MacroValue, name: &str, args: &[MacroValue]) -> ActionOutcome {
        self.0.action(target, name, args)
    }

    fn send_event(&mut self, object: Option<EntityId>, name: &str) {
        self.0.send_event(object, name);
    }

    fn call(&mut self, t: &MacroValue, name: &str, a: &[MacroValue]) -> Option<MacroValue> {
        self.0.call(t, name, a)
    }

    fn is_gone(&self, entity: EntityId) -> bool {
        entity == eid(4)
    }
}

/// T09-272: a `foreach` passes over the members of its group that are gone, wherever they stand.
#[test]
fn a_foreach_passes_over_a_member_that_is_gone() {
    for (group, visited) in [
        (vec![4, 2, 4, 3, 4], vec![eid(2), eid(3)]),
        (vec![4], vec![]),
        (vec![], vec![]),
    ] {
        let program = main_fn(
            vec![
                MacroStatement::Foreach {
                    var: "M".into(),
                    collection: "Group".into(),
                    body: block(vec![action(var("M"), "Recharge", false)]),
                },
                send("End"),
            ],
            vec![],
        );
        let mut rt = MacroRuntime::new(HZ);
        let members = MacroValue::Entities(group.into_iter().map(eid).collect());
        rt.add_instance(eid(1), program, "Main", vars(&[("Group", members)]));
        let mut host = Destroyed(Log::default());
        rt.boot(&mut host);
        let (last, on) = host.0.lines.split_last().unwrap();
        let wanted: Vec<String> = visited
            .into_iter()
            .map(|e: EntityId| format!("action Recharge {:?}", MacroValue::Entity(e)))
            .collect();
        assert_eq!(on, wanted);
        assert!(last.contains("End"), "the macro goes on: {last}");
    }
}

#[test]
fn a_destroyed_entity_compares_equal_to_null() {
    // `If (Crew Eq NULL) Send Gone  else Send Here` and the same with `Ne`.
    let test = |var_name: &str, op: CompareOp| MacroStatement::If {
        clauses: vec![(
            BoolExpr::Compare {
                op,
                left: var(var_name),
                right: ObjExpr::Null,
            },
            block(vec![send("Yes")]),
        )],
        otherwise: Some(block(vec![send("No")])),
    };
    let run = |entity: EntityId, op: CompareOp| {
        let program = main_fn(vec![test("Crew", op)], vec![]);
        let mut rt = MacroRuntime::new(HZ);
        rt.add_instance(
            eid(1),
            program,
            "Main",
            vars(&[("Crew", MacroValue::Entity(entity))]),
        );
        let mut host = Destroyed(Log::default());
        rt.boot(&mut host);
        host.0.lines.join("|")
    };
    assert!(run(eid(4), CompareOp::Eq).starts_with("event Yes"));
    assert!(run(eid(4), CompareOp::Ne).starts_with("event No"));
    assert!(run(eid(5), CompareOp::Eq).starts_with("event No"));
    assert!(run(eid(5), CompareOp::Ne).starts_with("event Yes"));
}

#[test]
fn a_slip_of_the_script_is_told_from_what_the_engine_lacks() {
    let act = |object: &str, name: &str| MacroStatement::Action {
        object: var(object),
        name: name.into(),
        args: vec![],
        is_async: false,
    };
    let program = main_fn(
        vec![
            act("Nobody", "Unknown"),
            act("Crew", "Unknown"),
            MacroStatement::Run {
                object: var("Nobody"),
                function: "Main".into(),
                is_async: true,
            },
        ],
        vec![],
    );
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        program,
        "Main",
        vars(&[("Crew", MacroValue::Entity(eid(4)))]),
    );
    rt.boot(&mut Log::default());
    let counted: Vec<&str> = rt.unsupported().keys().map(String::as_str).collect();
    assert_eq!(
        counted,
        [
            "Action Unknown",
            "Action Unknown (empty variable)",
            "RunAsync Main (empty variable)",
        ]
    );
}

// ---- T09-857: a `Send` runs the threads waiting for it before the sender goes on -------------

fn known(name: &str) -> MacroStatement {
    action(ObjExpr::This, name, false)
}

fn function(
    name: &str,
    statements: Vec<MacroStatement>,
    handlers: Vec<MacroHandler>,
) -> MacroFunction {
    MacroFunction {
        name: name.into(),
        class: String::new(),
        body: block(statements),
        handlers,
    }
}

fn on(condition: BoolExpr, statements: Vec<MacroStatement>) -> MacroHandler {
    MacroHandler {
        id: 0,
        condition,
        body: block(statements),
    }
}

/// A sender entity 1 (`Send This.Go`, then `KnownAfter`) and a waiter entity 2 that waits for
/// `Go` of entity 1 and then does `KnownWoken`.
fn sender_and_waiter(rt: &mut MacroRuntime) {
    rt.add_instance(
        eid(1),
        main_fn(
            vec![wait_secs(0.1), send("Go"), known("KnownAfter")],
            vec![],
        ),
        "Main",
        BTreeMap::new(),
    );
    rt.add_instance(
        eid(2),
        main_fn(
            vec![
                MacroStatement::Wait(event_on("Sender", "Go")),
                known("KnownWoken"),
            ],
            vec![],
        ),
        "Main",
        vars(&[("Sender", MacroValue::Entity(eid(1)))]),
    );
}

fn names(log: &Log) -> Vec<String> {
    log.lines
        .iter()
        .map(|l| l.split_whitespace().take(2).collect::<Vec<_>>().join(" "))
        .collect()
}

/// The thread that waits for the event goes on inside the send, before the sender's next
/// statement (`main-loop.md` section 7: "runs them at once, inside the send, before it returns").
#[test]
fn a_waiting_thread_runs_inside_the_send_before_the_sender_goes_on() {
    let mut rt = MacroRuntime::new(HZ);
    sender_and_waiter(&mut rt);
    let mut log = Log::default();
    rt.boot(&mut log);
    for _ in 0..10 {
        rt.think(DT, &mut log);
    }
    assert_eq!(
        names(&log),
        ["event Go", "action KnownWoken", "action KnownAfter"],
    );
}

/// The copy of the event that comes back from the host does not wake the thread a second time,
/// nor one that began to wait after the send ("an event sent before the `Wait` was reached is not
/// heard").
#[test]
fn the_copy_that_comes_back_from_the_host_wakes_no_waiter() {
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        main_fn(
            vec![wait_secs(0.1), send("Go"), known("KnownAfter")],
            vec![],
        ),
        "Main",
        BTreeMap::new(),
    );
    // Waits for `Go` twice: the second wait begins after the send.
    rt.add_instance(
        eid(2),
        main_fn(
            vec![
                MacroStatement::Wait(event_on("Sender", "Go")),
                known("KnownFirst"),
                MacroStatement::Wait(event_on("Sender", "Go")),
                known("KnownSecond"),
            ],
            vec![],
        ),
        "Main",
        vars(&[("Sender", MacroValue::Entity(eid(1)))]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    for _ in 0..10 {
        rt.think(DT, &mut log);
    }
    rt.deliver_event("Go", Some(eid(1)), &mut log);
    assert!(names(&log).contains(&"action KnownFirst".to_string()));
    assert!(
        !names(&log).contains(&"action KnownSecond".to_string()),
        "the second wait began after the send: {:?}",
        log.lines
    );
    // A genuine second `Go` (from the engine) is heard.
    rt.deliver_event("Go", Some(eid(1)), &mut log);
    assert!(names(&log).contains(&"action KnownSecond".to_string()));
}

/// A handler is started by the send as a new thread and runs after the sender goes on: the
/// original does not run it inside the send.
#[test]
fn a_handler_still_runs_after_the_sender_goes_on() {
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        main_fn(
            vec![wait_secs(0.1), send("Go"), known("KnownAfter")],
            vec![],
        ),
        "Main",
        BTreeMap::new(),
    );
    rt.add_instance(
        eid(2),
        main_fn(
            vec![MacroStatement::Wait(BoolExpr::False)],
            vec![on(event_on("Sender", "Go"), vec![known("KnownHandler")])],
        ),
        "Main",
        vars(&[("Sender", MacroValue::Entity(eid(1)))]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    for _ in 0..10 {
        rt.think(DT, &mut log);
    }
    // What the host does with the queued event: hand it back.
    rt.deliver_event("Go", Some(eid(1)), &mut log);
    assert_eq!(
        names(&log),
        ["event Go", "action KnownAfter", "action KnownHandler"],
    );
}

/// An event the engine raises (a hit's `Damaged`, a death) is not a script's send: waiters and
/// handlers both hear it, as before, and the handler's thread runs after the event.
#[test]
fn an_event_of_the_engine_wakes_waiters_and_handlers_alike() {
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(2),
        main_fn(
            vec![
                MacroStatement::Wait(event_on("Boss", "Damaged")),
                known("KnownWaiter"),
            ],
            vec![on(event_on("Boss", "Damaged"), vec![known("KnownHandler")])],
        ),
        "Main",
        vars(&[("Boss", MacroValue::Entity(eid(9)))]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    rt.deliver_event("Damaged", Some(eid(9)), &mut log);
    assert_eq!(names(&log), ["action KnownWaiter", "action KnownHandler"]);
}

/// A woken thread that sends in its turn settles its own waiters before it goes on, and all of
/// that before the first sender's next statement.
#[test]
fn nested_sends_settle_depth_first() {
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        main_fn(
            vec![wait_secs(0.1), send("One"), known("KnownLast")],
            vec![],
        ),
        "Main",
        BTreeMap::new(),
    );
    // Wakes on One, sends Two, then acts.
    rt.add_instance(
        eid(2),
        main_fn(
            vec![
                MacroStatement::Wait(event_on("First", "One")),
                known("KnownB1"),
                send("Two"),
                known("KnownB2"),
            ],
            vec![],
        ),
        "Main",
        vars(&[("First", MacroValue::Entity(eid(1)))]),
    );
    // Wakes on Two.
    rt.add_instance(
        eid(3),
        main_fn(
            vec![
                MacroStatement::Wait(event_on("Second", "Two")),
                known("KnownC"),
            ],
            vec![],
        ),
        "Main",
        vars(&[("Second", MacroValue::Entity(eid(2)))]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    for _ in 0..10 {
        rt.think(DT, &mut log);
    }
    assert_eq!(
        names(&log),
        [
            "event One",
            "action KnownB1",
            "event Two",
            "action KnownC",
            "action KnownB2",
            "action KnownLast",
        ],
    );
}

/// A woken thread that ends every thread of its interpreter takes the sender with it: the sender
/// does not run on, and nothing is left half done.
#[test]
fn a_woken_thread_that_ends_the_sender_stops_it_for_good() {
    let program = Arc::new(MacroProgram {
        functions: vec![
            function(
                "Main",
                vec![
                    MacroStatement::Run {
                        object: ObjExpr::This,
                        function: "Waiter".into(),
                        is_async: true,
                    },
                    wait_secs(0.1),
                    send("Go"),
                    known("KnownAfter"),
                ],
                vec![],
            ),
            function(
                "Waiter",
                vec![
                    MacroStatement::Wait(event_on("Me", "Go")),
                    known("KnownWoken"),
                    MacroStatement::ExitAllThreads,
                ],
                vec![],
            ),
        ],
    });
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        program,
        "Main",
        vars(&[("Me", MacroValue::Entity(eid(1)))]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    for _ in 0..10 {
        rt.think(DT, &mut log);
    }
    assert_eq!(names(&log), ["event Go", "action KnownWoken"]);
    assert_eq!(rt.thread_count(), 0);
}

/// A chain of waiting threads, each sending the event the next waits for, does not nest without
/// limit: past [`MAX_SEND_DEPTH`] the rest wakes after the sender blocks (and is counted), the way
/// every send did before, and the whole chain still runs to its end.
#[test]
fn a_chain_of_sends_stops_nesting_at_the_depth_limit() {
    let links = MAX_SEND_DEPTH as usize + 8;
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        main_fn(vec![wait_secs(0.1), send("E")], vec![]),
        "Main",
        BTreeMap::new(),
    );
    for k in 2..=links as u32 {
        rt.add_instance(
            eid(k),
            main_fn(
                vec![MacroStatement::Wait(event_on("Prev", "E")), send("E")],
                vec![],
            ),
            "Main",
            vars(&[("Prev", MacroValue::Entity(eid(k - 1)))]),
        );
    }
    let mut log = Log::default();
    rt.boot(&mut log);
    for _ in 0..10 {
        rt.think(DT, &mut log);
    }
    assert!(
        rt.unsupported()
            .contains_key("Send (nested too deep, woken after the sender)"),
        "the limit was reached"
    );
    let sent = |log: &Log| log.lines.len();
    assert!(sent(&log) <= MAX_SEND_DEPTH as usize + 2, "{}", sent(&log));
    // What the host does with the events: hand each back, in order, until nothing new comes.
    let mut handed = 0;
    while handed < log.sent.len() {
        let (name, object) = log.sent[handed].clone();
        handed += 1;
        rt.deliver_event(&name, object, &mut log);
    }
    assert_eq!(log.sent.len(), links, "every link of the chain sent");
}

/// A game saved before the interpreter remembered its own sends has no such list: it loads, with
/// none.
#[test]
fn a_runtime_saved_before_sends_were_remembered_loads() {
    let mut rt = MacroRuntime::new(HZ);
    sender_and_waiter(&mut rt);
    let mut log = Log::default();
    rt.boot(&mut log);
    let bytes = rmp_serde::to_vec_named(&rt).expect("encodes");
    let mut whole: rmpv::Value = rmpv::decode::read_value(&mut &*bytes).expect("reads back");
    let rmpv::Value::Map(pairs) = &mut whole else {
        panic!("the runtime is a map");
    };
    let before = pairs.len();
    pairs.retain(|(key, _)| key.as_str() != Some("inline_sends"));
    assert_eq!(pairs.len(), before - 1, "the field was there");
    let mut older = Vec::new();
    rmpv::encode::write_value(&mut older, &whole).expect("encodes");
    let loaded: MacroRuntime = rmp_serde::from_slice(&older).expect("an older save loads");
    assert_eq!(loaded.thread_count(), rt.thread_count());
    assert!(loaded.inline_sends.is_empty());
    // And the loaded game goes on.
    let mut loaded = loaded;
    for _ in 0..10 {
        loaded.think(DT, &mut log);
    }
    assert_eq!(
        names(&log),
        ["event Go", "action KnownWoken", "action KnownAfter"],
    );
}

/// The shape of `4_4_bossarena`'s closing hand: the circle's handler sends `DiamondDestroyed` and
/// only then marks the diamond as gone; the hand, waiting for it with a time limit, asks the mark
/// as it wakes. In the original's order it still sees the diamond whole and does not set the boss
/// back to `Standard` (after the chapter had set it to see through walls).
#[test]
fn a_waiter_woken_by_a_send_still_sees_what_the_sender_changes_next() {
    let program = Arc::new(MacroProgram {
        functions: vec![
            function(
                "Main",
                vec![
                    MacroStatement::Assign {
                        var: "Status".into(),
                        value: ObjExpr::Int(1),
                    },
                    MacroStatement::Run {
                        object: ObjExpr::This,
                        function: "Hand".into(),
                        is_async: true,
                    },
                    wait_secs(0.5),
                    send("Destroyed"),
                    MacroStatement::Assign {
                        var: "Status".into(),
                        value: ObjExpr::Int(0),
                    },
                    wait_secs(1.0),
                ],
                vec![],
            ),
            function(
                "Hand",
                vec![
                    MacroStatement::Wait(BoolExpr::Or(
                        Box::new(BoolExpr::Time(ObjExpr::Float(2.0))),
                        Box::new(event_on("Me", "Destroyed")),
                    )),
                    MacroStatement::If {
                        clauses: vec![(
                            BoolExpr::Compare {
                                op: CompareOp::Eq,
                                left: var("Status"),
                                right: ObjExpr::Int(0),
                            },
                            block(vec![known("KnownStandard")]),
                        )],
                        otherwise: None,
                    },
                    known("KnownHandDone"),
                ],
                vec![],
            ),
        ],
    });
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(
        eid(1),
        program,
        "Main",
        vars(&[("Me", MacroValue::Entity(eid(1)))]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    for _ in 0..120 {
        rt.think(DT, &mut log);
    }
    assert_eq!(names(&log), ["event Destroyed", "action KnownHandDone"]);
}

/// `Action Object.StartFunction("Main")`.
fn start_main(object: &str, is_async: bool) -> MacroStatement {
    MacroStatement::Action {
        object: var(object),
        name: "StartFunction".into(),
        args: vec![MacroVariant::Str("Main".into())],
        is_async,
    }
}

/// The start of `2_2_deserted_base`: the chapter's script starts the scene of the Bulldroid behind
/// the gate, which lasts until the Bulldroid is dead, and then says that the chapter is over.
fn chapter_with_a_scene(is_async: bool) -> (MacroRuntime, Log) {
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance_with_auto_start(
        eid(2),
        main_fn(
            vec![MacroStatement::Wait(event_on("Tank", "Killed"))],
            vec![],
        ),
        "Main",
        vars(&[("Tank", MacroValue::Entity(eid(5)))]),
        false,
    );
    rt.add_instance(
        eid(1),
        main_fn(
            vec![start_main("Scene", is_async), send("ChapterEnded")],
            vec![],
        ),
        "Main",
        vars(&[("Scene", MacroValue::Entity(eid(2)))]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    for _ in 0..60 {
        rt.think(DT, &mut log);
    }
    (rt, log)
}

/// T09-862: the action lasts as long as the function it started, so the chapter does not end (and
/// the gate does not go) while the scene plays.
#[test]
fn start_function_waits_for_the_function_it_started() {
    let (mut rt, mut log) = chapter_with_a_scene(false);
    assert_eq!(event_names(&log), Vec::<&str>::new(), "the scene plays");
    rt.deliver_event("Killed", Some(eid(5)), &mut log);
    assert_eq!(event_names(&log), ["ChapterEnded"]);
    assert_eq!(rt.thread_count(), 0);
    assert!(rt.unsupported().is_empty(), "{:?}", rt.unsupported());
}

#[test]
fn an_async_start_function_goes_on_at_once() {
    let (rt, log) = chapter_with_a_scene(true);
    assert_eq!(event_names(&log), ["ChapterEnded"]);
    assert_eq!(rt.thread_count(), 1, "the scene still plays");
}

/// A function the target does not have starts nothing, so there is nothing to wait for.
#[test]
fn start_function_of_a_missing_function_does_not_wait() {
    let mut rt = MacroRuntime::new(HZ);
    let mut missing = start_main("Scene", false);
    if let MacroStatement::Action { args, .. } = &mut missing {
        *args = vec![MacroVariant::Str("Missing".into())];
    }
    rt.add_instance_with_auto_start(
        eid(2),
        main_fn(vec![], vec![]),
        "Main",
        BTreeMap::new(),
        false,
    );
    rt.add_instance(
        eid(1),
        main_fn(vec![missing, send("After")], vec![]),
        "Main",
        vars(&[("Scene", MacroValue::Entity(eid(2)))]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    assert_eq!(log.sent, [("After".to_string(), Some(eid(1)))]);
    assert_eq!(rt.unsupported().get("Action StartFunction"), Some(&1));
}

/// The handlers of a function whose body only waits for another one end with it, as after a `Wait`.
#[test]
fn a_function_that_waits_for_a_started_one_ends_its_handlers_with_it() {
    let mut rt = MacroRuntime::new(HZ);
    let tank = MacroValue::Entity(eid(5));
    rt.add_instance_with_auto_start(
        eid(2),
        main_fn(
            vec![MacroStatement::Wait(event_on("Tank", "Killed"))],
            vec![],
        ),
        "Main",
        vars(&[("Tank", tank.clone())]),
        false,
    );
    let handler = MacroHandler {
        id: 1,
        condition: event_on("Tank", "Late"),
        body: block(vec![send("Late")]),
    };
    rt.add_instance(
        eid(1),
        main_fn(vec![start_main("Scene", false)], vec![handler]),
        "Main",
        vars(&[("Scene", MacroValue::Entity(eid(2))), ("Tank", tank)]),
    );
    let mut log = Log::default();
    rt.boot(&mut log);
    rt.deliver_event("Killed", Some(eid(5)), &mut log);
    rt.deliver_event("Late", Some(eid(5)), &mut log);
    assert_eq!(event_names(&log), Vec::<&str>::new());
}

/// A runtime with one instance: `Main` waits for `Hall.Over` and has `handlers`; `Hall` is
/// entity 1, `Lift` 2, `Switch` 3, and the instance has the variable `X`, which is 0.
fn a_hall(handlers: Vec<(BoolExpr, &str)>) -> (MacroRuntime, Log) {
    let handlers = handlers
        .into_iter()
        .map(|(condition, event)| MacroHandler {
            id: 0,
            condition,
            body: block(vec![send(event)]),
        })
        .collect();
    let program = main_fn(
        vec![MacroStatement::Wait(event_on("Hall", "Over"))],
        handlers,
    );
    let mut rt = MacroRuntime::new(HZ);
    let bound = vars(&[
        ("Hall", MacroValue::Entity(eid(1))),
        ("Lift", MacroValue::Entity(eid(2))),
        ("Switch", MacroValue::Entity(eid(3))),
        ("X", MacroValue::Int(0)),
    ]);
    rt.add_instance(eid(9), program, "Main", bound);
    let mut log = Log::default();
    rt.boot(&mut log);
    (rt, log)
}

/// Let `seconds` pass.
fn pass(rt: &mut MacroRuntime, log: &mut Log, seconds: u32) {
    for _ in 0..seconds * HZ {
        rt.think(DT, log);
    }
}

fn sent(log: &Log, event: &str) -> usize {
    log.sent.iter().filter(|(e, _)| e == event).count()
}

fn seconds(s: f64) -> BoolExpr {
    BoolExpr::Time(ObjExpr::Float(s))
}

fn both<T>(a: T, b: T) -> (Box<T>, Box<T>) {
    (Box::new(a), Box::new(b))
}

/// T09-866: `On ((event(Hall.Entered)) and then (220 sec))`: the seconds are counted from the
/// event, not from when the handler was armed (`7_2_city_part_ii`'s general came at once).
#[test]
fn the_seconds_after_and_then_begin_with_the_first_part() {
    let (a, b) = both(event_on("Hall", "Entered"), seconds(20.0));
    let (mut rt, mut log) = a_hall(vec![(BoolExpr::AndThen(a, b), "General")]);
    pass(&mut rt, &mut log, 60);
    assert_eq!(sent(&log, "General"), 0, "nobody entered yet");
    rt.deliver_event("Entered", Some(eid(1)), &mut log);
    pass(&mut rt, &mut log, 19);
    assert_eq!(sent(&log, "General"), 0, "not before its time");
    pass(&mut rt, &mut log, 2);
    assert_eq!(sent(&log, "General"), 1);
    pass(&mut rt, &mut log, 21);
    assert_eq!(sent(&log, "General"), 2, "the second part begins again");
    rt.deliver_event("Over", Some(eid(1)), &mut log);
    pass(&mut rt, &mut log, 60);
    assert_eq!(sent(&log, "General"), 2, "the function has ended");
}

/// T09-866: once the first part of an `and then` has been, every further second part runs the
/// handler again (the secret lift of `2_3_branchester` goes down, and up, and down).
#[test]
fn an_and_then_hears_its_second_part_again_and_again() {
    let (a, b) = both(
        BoolExpr::Every(Box::new(event_on("Lift", "Down"))),
        event_on("Switch", "Used"),
    );
    let (mut rt, mut log) = a_hall(vec![(BoolExpr::AndThen(a, b), "Up")]);
    rt.deliver_event("Used", Some(eid(3)), &mut log);
    assert_eq!(sent(&log, "Up"), 0, "the lift is not down yet");
    for times in 1..=3 {
        rt.deliver_event("Down", Some(eid(2)), &mut log);
        pass(&mut rt, &mut log, 1);
        rt.deliver_event("Used", Some(eid(3)), &mut log);
        assert_eq!(sent(&log, "Up"), times);
    }
}

/// T09-866: `On ((event(This.Died)) and then (X==0))`: the comparison is asked as the event is
/// heard, not a tick later, when the function has ended with the same event (the rider of
/// `7_4_arenas_junglestadium`'s fighter falls with it).
#[test]
fn an_and_then_asks_a_comparison_at_once() {
    for (value, times) in [(0, 1), (1, 0)] {
        let (a, b) = both(
            event_on("Hall", "Over"),
            BoolExpr::Compare {
                op: CompareOp::Eq,
                left: var("X"),
                right: ObjExpr::Int(value),
            },
        );
        let (mut rt, mut log) = a_hall(vec![(BoolExpr::AndThen(a, b), "Fall")]);
        pass(&mut rt, &mut log, 1);
        rt.deliver_event("Over", Some(eid(1)), &mut log);
        pass(&mut rt, &mut log, 1);
        assert_eq!(sent(&log, "Fall"), times, "X == {value}");
    }
}

/// T09-866: each part of an `or` is heard once by itself, so the handler may run for both.
#[test]
fn each_part_of_an_or_runs_the_handler_once() {
    let (a, b) = both(seconds(30.0), event_on("Hall", "Cleared"));
    let (mut rt, mut log) = a_hall(vec![(BoolExpr::Or(a, b), "Next")]);
    pass(&mut rt, &mut log, 5);
    for _ in 0..2 {
        rt.deliver_event("Cleared", Some(eid(1)), &mut log);
    }
    assert_eq!(sent(&log, "Next"), 1, "the event is heard once");
    pass(&mut rt, &mut log, 100);
    assert_eq!(sent(&log, "Next"), 2, "and the time once");
}

/// T09-866: an `every` inside another condition goes on being heard: the press button of
/// `6_3_snow_base` (`(every …) and (X==0)`) and the cans of `5_6_skyislands` (`(every …) or …`)
/// worked only once.
#[test]
fn an_every_inside_another_condition_is_heard_each_time() {
    let used = || Box::new(BoolExpr::Every(Box::new(event_on("Switch", "Used"))));
    let alive = Box::new(BoolExpr::Compare {
        op: CompareOp::Eq,
        left: var("X"),
        right: ObjExpr::Int(0),
    });
    let (mut rt, mut log) = a_hall(vec![
        (BoolExpr::And(used(), alive), "Press"),
        (
            BoolExpr::Or(used(), Box::new(event_on("Lift", "Down"))),
            "Round",
        ),
    ]);
    for times in 1..=3 {
        rt.deliver_event("Used", Some(eid(3)), &mut log);
        pass(&mut rt, &mut log, 1);
        assert_eq!((sent(&log, "Press"), sent(&log, "Round")), (times, times));
    }
    for _ in 0..2 {
        rt.deliver_event("Down", Some(eid(2)), &mut log);
    }
    assert_eq!(sent(&log, "Round"), 4, "the other part has no `every`");
}

/// T09-866: `2 times ((event(Hall.Kill)) or (10 sec))`: each time either part counts, both begin
/// again (the waves of `1_8_bossarena`).
#[test]
fn a_count_begins_its_seconds_again_each_time() {
    let (a, b) = both(event_on("Hall", "Kill"), seconds(10.0));
    let twice = BoolExpr::Counter {
        count: 2,
        inner: Box::new(BoolExpr::Or(a, b)),
    };
    let (mut rt, mut log) = a_hall(vec![(twice, "Wave")]);
    pass(&mut rt, &mut log, 7);
    rt.deliver_event("Kill", Some(eid(1)), &mut log);
    pass(&mut rt, &mut log, 8);
    assert_eq!(sent(&log, "Wave"), 0, "ten seconds from the kill");
    pass(&mut rt, &mut log, 3);
    assert_eq!(sent(&log, "Wave"), 1);
    pass(&mut rt, &mut log, 60);
    assert_eq!(sent(&log, "Wave"), 1, "two times, once");
}

/// T09-867: what a script waits for behind another wait is not listened for yet, but named.
#[test]
fn every_event_a_script_names_is_told_before_it_is_waited_for() {
    let handler = MacroHandler {
        id: 65,
        condition: event_on("Later", "Destroyed"),
        body: block(vec![MacroStatement::Wait(event_on("Last", "Used"))]),
    };
    let program = main_fn(
        vec![
            MacroStatement::Wait(event_on("First", "Activated")),
            MacroStatement::Wait(event_on("Second", "Started")),
        ],
        vec![handler],
    );
    let objects = vars(&[
        ("First", MacroValue::Entity(eid(1))),
        ("Second", MacroValue::Entity(eid(2))),
        ("Later", MacroValue::Entity(eid(3))),
        ("Last", MacroValue::Entity(eid(4))),
    ]);
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(eid(9), program, "Main", objects);
    rt.boot(&mut Log::default());
    let named: Vec<(EntityId, EntityId, String)> = [
        (1, "Activated"),
        (2, "Started"),
        (3, "Destroyed"),
        (4, "Used"),
    ]
    .map(|(object, name)| (eid(9), eid(object), name.to_owned()))
    .to_vec();
    assert_eq!(rt.events_named(), named);
    assert!(!rt.awaited_events().contains(&(eid(2), "Started".into())));
}

/// A host with `players` players: asks for them, counts them, and notes which spawner was started.
struct Crowd {
    players: usize,
    started: Vec<String>,
}

impl MacroHost for Crowd {
    fn action(&mut self, target: &MacroValue, name: &str, _args: &[MacroValue]) -> ActionOutcome {
        self.started.push(format!("{name} {:?}", target.entity()));
        ActionOutcome::Done
    }

    fn send_event(&mut self, _object: Option<EntityId>, _name: &str) {}

    fn call(&mut self, target: &MacroValue, name: &str, _a: &[MacroValue]) -> Option<MacroValue> {
        let _ = target;
        match name {
            "GetAllPlayersInRange" => Some(MacroValue::Entities(
                (0..self.players as u32).map(eid).collect(),
            )),
            "macGetMembersCount" => Some(MacroValue::Int(self.players as i64)),
            _ => None,
        }
    }
}

/// T08-126: the script of the Transformer's helicopters (`6_5`), as it is built: wait, ask for the players of the chapter,
/// count them, start the group for that number, then wait for ever with a handler for what is made.
fn vehicle_count_program() -> Arc<MacroProgram> {
    let ask = MacroStatement::Assign {
        var: "AllPlayers".into(),
        value: ObjExpr::Call {
            object: Some(Box::new(var("WorldInfo"))),
            name: "GetAllPlayersInRange".into(),
            args: vec![MacroVariant::Var("Chapter".into()), MacroVariant::Int(1000)],
        },
    };
    let count = MacroStatement::Assign {
        var: "n".into(),
        value: ObjExpr::Call {
            object: None,
            name: "macGetMembersCount".into(),
            args: vec![MacroVariant::Var("AllPlayers".into())],
        },
    };
    let one = |op, k| BoolExpr::Compare {
        op,
        left: var("n"),
        right: ObjExpr::Int(k),
    };
    let decide = MacroStatement::If {
        clauses: vec![
            (
                one(CompareOp::Eq, 1),
                block(vec![action(var("Alone"), "RespawnByGroup", false)]),
            ),
            (
                one(CompareOp::Gt, 1),
                block(vec![action(var("Together"), "RespawnByGroup", false)]),
            ),
        ],
        otherwise: None,
    };
    let handler = MacroHandler {
        id: 1,
        condition: BoolExpr::Every(Box::new(event_on("Alone", "SpawneeAvailable"))),
        body: block(vec![action(var("Alone"), "KnownSet", false)]),
    };
    Arc::new(MacroProgram {
        functions: vec![MacroFunction {
            name: "SpawnVehicles".into(),
            class: String::new(),
            body: block(vec![
                wait_secs(0.1),
                ask,
                count,
                decide,
                MacroStatement::Wait(BoolExpr::False),
            ]),
            handlers: vec![handler],
        }],
    })
}

/// T08-126: a player who comes in while the chapter is played is counted by the script that makes the vehicles: the
/// group for the new number starts, once, without a second thread of the whole script and without its handlers
/// armed again; before the chapter runs, or for a player who only comes back, nothing starts.
#[test]
fn a_player_who_comes_in_is_counted_again_by_the_script_that_makes_vehicles() {
    let objects = vars(&[
        ("WorldInfo", MacroValue::Entity(eid(100))),
        ("Chapter", MacroValue::Entity(eid(101))),
        ("Alone", MacroValue::Entity(eid(102))),
        ("Together", MacroValue::Entity(eid(103))),
    ]);
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(eid(9), vehicle_count_program(), "SpawnVehicles", objects);
    let mut host = Crowd {
        players: 1,
        started: Vec::new(),
    };
    let running = |c: EntityId| c == eid(101);
    let nothing = |_: EntityId| false;
    assert_eq!(rt.count_players_again(1, &running), 0, "before the boot");
    rt.boot(&mut host);
    for _ in 0..12 {
        rt.think(DT, &mut host);
    }
    assert_eq!(
        host.started,
        [format!("RespawnByGroup {:?}", Some(eid(102)))]
    );
    let handlers = rt.handlers.len();
    let threads = rt.thread_count();

    assert_eq!(rt.count_players_again(1, &running), 0, "the baseline");
    assert_eq!(rt.count_players_again(1, &running), 0, "nobody new");
    // Two players, but the chapter is not the one played: nothing starts.
    host.players = 2;
    assert_eq!(rt.count_players_again(2, &nothing), 0);
    // Three: the script counts again, three, and the group for "together" starts.
    host.players = 3;
    assert_eq!(rt.count_players_again(3, &running), 1);
    for _ in 0..12 {
        rt.think(DT, &mut host);
    }
    assert_eq!(
        host.started,
        [
            format!("RespawnByGroup {:?}", Some(eid(102))),
            format!("RespawnByGroup {:?}", Some(eid(103))),
        ]
    );
    assert_eq!(
        rt.handlers.len(),
        handlers,
        "the handlers are not armed twice"
    );
    assert_eq!(rt.thread_count(), threads, "the copy ended at its cut");
    // A fourth: the copy is there already and runs again; a player who leaves and comes back is not new.
    host.players = 4;
    assert_eq!(rt.count_players_again(4, &running), 1);
    assert_eq!(rt.instances[0].program.functions.len(), 2, "one copy only");
    assert_eq!(rt.count_players_again(3, &running), 0);
    assert_eq!(rt.count_players_again(4, &running), 0);
}

/// T08-165: the script of the hovercraft of `5_2`: it asks for everybody in the level, once, starts the group for that
/// number and then a function that watches the craft.
fn level_count_program() -> Arc<MacroProgram> {
    let mut program = (*vehicle_count_program()).clone();
    let main = &mut program.functions[0];
    main.name = "Main".into();
    main.handlers.clear();
    main.body.statements.pop();
    if let MacroStatement::Assign {
        value: ObjExpr::Call { args, .. },
        ..
    } = &mut main.body.statements[1]
    {
        args.clear();
    }
    spawn_as(&mut main.body.statements[3], "SpawnGroup");
    main.body
        .statements
        .push(action(var("WorldInfo"), "Watch", false));
    Arc::new(program)
}

/// The spawn actions of the `If` statement are `name` from now on.
fn spawn_as(statement: &mut MacroStatement, to: &str) {
    if let MacroStatement::If { clauses, .. } = statement {
        for (_, body) in clauses {
            for s in &mut body.statements {
                if let MacroStatement::Action { name, .. } = s {
                    *name = to.into();
                }
            }
        }
    }
}

/// T08-165: a function that counted everybody in the level, once it has run, counts again for each who comes later, also the first one
/// on a server that nobody was on; what follows the craft in the script is not run twice, and a function that only
/// a script starts is not run at all.
#[test]
fn a_level_that_counted_everybody_at_its_start_counts_the_late_ones_too() {
    let objects = vars(&[
        ("WorldInfo", MacroValue::Entity(eid(100))),
        ("Alone", MacroValue::Entity(eid(102))),
        ("Together", MacroValue::Entity(eid(103))),
    ]);
    let mut rt = MacroRuntime::new(HZ);
    rt.add_instance(eid(9), level_count_program(), "Main", objects.clone());
    rt.add_instance_with_auto_start(eid(10), level_count_program(), "Main", objects, false);
    let mut host = Crowd {
        players: 0,
        started: Vec::new(),
    };
    let nothing = |_: EntityId| false;
    rt.boot(&mut host);
    assert_eq!(rt.count_players_again(0, &nothing), 0, "nobody is on it");
    for _ in 0..12 {
        rt.think(DT, &mut host);
    }
    let watch = format!("Watch {:?}", Some(eid(100)));
    assert_eq!(host.started, std::slice::from_ref(&watch));
    let once = |id| format!("{SPAWN_GROUP_ONCE} {:?}", Some(eid(id)));
    for (players, started) in [(1, 102), (2, 103), (3, 103)] {
        host.started.clear();
        host.players = players;
        assert_eq!(rt.count_players_again(players, &nothing), 1);
        assert_eq!(rt.count_players_again(players, &nothing), 0, "once each");
        for _ in 0..12 {
            rt.think(DT, &mut host);
        }
        assert_eq!(host.started, [once(started)], "{players} players");
    }
}
