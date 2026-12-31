//! The level-script (macro) interpreter, minimal slice (roadmap T09-070).
//!
//! Specs: `docs/re/wld-macro.md` (the tree, the binding rules, the help text's "a handler runs as
//! a new thread whenever its condition fires"), `docs/re/main-loop.md` sections 5.1 and 7 with
//! test vectors 25-28 (when a macro runs at all), `docs/re/trigger-area-rules.md` (the detector
//! commands this slice actually performs). The tree comes from [`ss2_sim::wld_macro`].
//!
//! ## Design
//!
//! * **Instances.** One [`MacroRuntime`] instance per `CMacroEntity` (the original's interpreter
//!   of that entity): its program, the function it runs, its own variables and the entity, which
//!   is `This` of the threads its boot starts.
//! * **Variables** (T09-265, read in the decompiled engine: the interpreter's variable list, the
//!   thread's own list, and the statements that read and assign them). Two kinds:
//!   * the instance's own: the entity's bindings with a value (a void binding has no name in the
//!     entity) and every name a `global var Type Name` statement declares (the statement sets the
//!     name to void, each time it runs);
//!   * each thread's own: every other name a thread assigns. A new thread starts with none: a
//!     handler's thread, a `Run`'s and a `StartFunction`'s alike.
//!
//!   A name is read from the thread first, then from the instance. An assignment (`x = …`, a
//!   `for`'s counter) goes to the instance when it has the name, otherwise to the thread; a
//!   `foreach` variable goes to whichever of the two has it, the thread first, otherwise to the
//!   thread. So two loops of `i` in two threads (`4_4_bossarena`'s `VulnerabilityControl`: its
//!   `Main` and its `Invulnerable` handler) count apart, while a declared `global var` is seen by
//!   every thread of the instance. `foreach` passes over a member of its group that is gone when its
//!   turn comes (T09-272).
//! * **`This`** belongs to a thread. `Run Obj.Function` starts the function of the running
//!   thread's program as a new thread of the **same instance** with `This` = `Obj` (one more
//!   thread of the caller's interpreter, whatever `Obj` is: a puppet, a flower, another macro
//!   entity), so it shares the caller's instance variables; a handler's thread has the `This`
//!   of the run that armed it; `StartFunction("Name", Obj)` starts `Name` in the target macro
//!   entity's instance with `This` = `Obj`. A `Run` and an `Action` of `StartFunction` last until
//!   the thread they started ends; `RunAsync` and `ActionAsync` go on at once (T09-862).
//! * **Boot once.** [`MacroRuntime::boot`] starts every instance's function exactly once, in the
//!   order the instances were added (the world's entity order), and runs each thread until it
//!   blocks (`main-loop.md` 5.1, vector 25: `CExecuteMacrosIterator` from
//!   `ResetWorldToChapter_internal`). Nothing ever sweeps the instances per frame afterwards.
//! * **Threads and the think queue.** A stand-in of ours: the original steps a thread from the
//!   macro entity's per-step call, a sent event and the end of a latent action, not from the think
//!   queue (`main-loop.md` 7). Here every thread is resumed only through one
//!   [`ss2_sim::ThinkQueue`] (the engine-generic think queue, `main-loop.md` 7), keyed by a
//!   per-thread id: `Wait N sec` is due = now + round(N × tick rate) (vector 26), a
//!   latent action that has to suspend is due = now + 1 tick (never this step, always
//!   the next, vector 27), and anything that wakes a thread (a matching event, a condition, a
//!   finished `Run`) schedules it at the current tick. Ties run in scheduling order (FIFO,
//!   vector 28) because that is the queue's own rule. A non-`Async` `Action` runs inline
//!   (`EnterLatent_t`): it creates no queue entry unless the host says it must suspend.
//! * **A `Send` and the threads waiting for it** (T09-857, `main-loop.md` section 7: "runs them at
//!   once, inside the send, before it returns"). The original's send finds the threads stopped at
//!   a `Wait` on that sender and event and runs each of them on, at once; the sending thread goes
//!   on afterwards. So does the interpreter: a `Send` statement settles the waiting threads it
//!   wakes before the sender's next statement ([`MAX_SEND_DEPTH`] sends deep; deeper, the old
//!   order: after the sender blocks). A **handler** (`On (…)`) is not run by the send: the original
//!   starts its body as a new thread that runs at the next pass of the interpreter, so a handler
//!   still runs after the sender goes on, and a hit's `Damaged` handler (which the engine, not a
//!   script, sends) reads the health after the hit. The copy of the event that goes on through the
//!   host (other listeners, the counts) therefore reaches only handlers when it arrives back
//!   ([`MacroRuntime::deliver_event`]): a thread that began waiting after the `Send` does not hear
//!   it ("an event sent before the `Wait` was reached is not heard").
//! * **Conditions** (`On (…)` handlers and condition `Wait`s) are small state machines fed two
//!   kinds of input: a delivered named event (`GameEvent::Named` from `crate::triggers`, matched
//!   by event name and by the object the event is on) and a per-tick poll. A handler runs **each**
//!   time its condition fires, until the run of its function ends (T09-866, read in the decompiled
//!   engine). What makes most of them run once is the part of the condition that listens: an
//!   `event(…)` and a `N sec` are heard once, and again only when something arms them anew:
//!   * `every (c)` arms `c` anew each time it fires, wherever it stands: `(every (a)) or (b)`
//!     fires on each `a` and on the first `b`;
//!   * `n times (c)` arms `c` anew each time and fires on the n-th;
//!   * `(a) and then (b)` asks `b` from the moment `a` has been, whose seconds begin then, and in
//!     the same moment; once `a` has been, each further `b` fires;
//!   * `(a) or (b)` asks `b` only when `a` does not fire, `(a) and (b)` only when it does: an
//!     event heard while `b` is false is spent;
//!   * `event all(…)` fires once every listed event has been seen; comparisons and `True` are
//!     level conditions, true on whatever input sees them true.
//!
//!   A block inside a function may have handlers of its own (T09-863): they are heard from the
//!   moment the thread enters the block until it leaves it, and the threads they started go on by
//!   themselves (`2_6_bossarena` gives its boss five seconds to reach a flower this way).
//! * **The host** ([`MacroHost`]) performs everything outside the interpreter: actions on world
//!   objects, `Send event`, calls. It answers [`ActionOutcome::Unsupported`]/`None` for what it
//!   does not know, and the interpreter **counts** that by kind ([`MacroRuntime::unsupported`])
//!   and carries on (an unsupported action finishes at once; an unsupported call yields `NULL`;
//!   an unsupported condition never fires) instead of failing. What the levels' own scripts get
//!   wrong is told apart (T09-793): an action or a `Run` on an empty variable, which the original
//!   warns of too, and a `Run` of a function the program does not have (`LookTarget` of `1_1`,
//!   `StartTanks` of `7_6`). A group with nobody in it and a target that is gone are no mistake
//!   and are not counted.
//!
//! * **A call on a group** (a variable that holds an array of handles: `Simbas.GetLastSpawned()`)
//!   is answered with nothing and never reaches the host ([`MacroRuntime::group_calls`] counts
//!   it): the original's call evaluation refuses anything but one object. An action on a group
//!   is the other way round (every member gets it, [`MacroValue::entities`]).
//!
//! * **What the scripts do can be followed** (T09-864): at the log level `debug` (`SS2_LOG=
//!   ss2_game::macros=debug`) every thread that starts and every action a script gives, with its
//!   arguments, whom it was for and what came of it, is a line of the log.
//!
//! Sim-safe: ordered maps only, no clock of its own (the caller passes `dt` and a fixed tick rate),
//! so the same calls always give the same host calls in the same order.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_sim::wld_macro::{
    ArithOp, BoolExpr, CompareOp, EventKind, MacroBlock, MacroFunction, MacroHandler, MacroProgram,
    MacroStatement, MacroVariant, ObjExpr,
};
use ss2_sim::{EntityId, ThinkQueue, due_tick_after};

use crate::triggers::TickRemainder;

/// Statements one thread may run in one resumption before it is made to yield to the next tick
/// (a script loop without a `Wait` must not hang the game).
pub const MAX_STEPS_PER_RUN: usize = 10_000;
/// Live threads per runtime; a `Run` past it is counted as unsupported instead of started.
pub const MAX_THREADS: usize = 4_096;
/// Most "host timers, then due threads" rounds one tick may take before the rest waits for the
/// next call (a script that keeps restarting a zero-delay latent action must not hang the game).
pub const MAX_SETTLE_ROUNDS: usize = 64;
/// Most `Send` statements that may run the threads they wake inside each other. The original's
/// interpreter nests its passes 100 deep before it warns of infinite recursion; a script chain
/// that is deeper than this here (a ping-pong of two threads that wait for each other's event)
/// falls back to waking the rest after the sender blocks.
pub const MAX_SEND_DEPTH: u32 = 32;
/// Most script sends whose copy has not come back from the host yet that are remembered
/// ([`MacroRuntime::deliver_event`]); the oldest is forgotten beyond it.
const MAX_INLINE_SENDS: usize = 1_024;

/// A value as a script sees it.
#[derive(Clone, Debug, PartialEq, Default, serde::Serialize, serde::Deserialize)]
pub enum MacroValue {
    /// `NULL`, an unbound name, or an unsupported call's result.
    #[default]
    Null,
    /// One entity.
    Entity(EntityId),
    /// A group of entities.
    Entities(Vec<EntityId>),
    /// An integer.
    Int(i64),
    /// A float.
    Float(f64),
    /// A boolean.
    Bool(bool),
    /// A string (or a resource path).
    Str(String),
    /// A point of the world (`macGetAttachmentAbsolutePlacement`) or another vector (an angle,
    /// a velocity: `macGetViewAngle`, `macGetLinearVelocity`).
    Position([f32; 3]),
    /// A placement, a rotation (x, y, z, w) and a position (T09-020g: `GetAbsPlacement`,
    /// `macQV`); a rotation alone (`macQ`, `macGetQ`) is one at the origin.
    Placement {
        /// The rotation, a unit quaternion.
        rotation: [f32; 4],
        /// The position.
        position: [f32; 3],
    },
}

impl MacroValue {
    /// The value as a number (`pub(crate)`: `crate::entities_macros`'s player queries, T09-071,
    /// read an optional numeric argument — e.g. `GetClosestPlayer`'s own `maxDistance` — the same
    /// way [`compare`] already does).
    pub(crate) fn number(&self) -> Option<f64> {
        match self {
            Self::Int(i) => Some(*i as f64),
            Self::Float(f) => Some(*f),
            Self::Bool(b) => Some(f64::from(u8::from(*b))),
            _ => None,
        }
    }

    /// The value as a string, if it is one (T09-071: `GetCharacters`'s class-name/alignment
    /// arguments).
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    /// Whether a script treats the value as true (`If`, `Wait`, an object condition).
    pub(crate) fn truthy(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Entity(e) => !e.is_null(),
            Self::Entities(v) => !v.is_empty(),
            Self::Int(i) => *i != 0,
            Self::Float(f) => *f != 0.0,
            Self::Bool(b) => *b,
            Self::Str(s) => !s.is_empty(),
            Self::Position(_) | Self::Placement { .. } => true,
        }
    }

    /// Every entity this value names (one, a group, or none).
    #[must_use]
    pub fn entities(&self) -> Vec<EntityId> {
        match self {
            Self::Entity(e) if !e.is_null() => vec![*e],
            Self::Entities(v) => v.clone(),
            _ => Vec::new(),
        }
    }

    /// Whether this is neither an object nor a group of them (`NULL`, a number, a text): an
    /// action on it is a slip of the level's own script.
    fn is_no_object(&self) -> bool {
        !matches!(self, Self::Entities(_)) && self.entity().is_none()
    }

    /// The single entity this value names, if it names exactly one.
    #[must_use]
    pub fn entity(&self) -> Option<EntityId> {
        match self {
            Self::Entity(e) if !e.is_null() => Some(*e),
            _ => None,
        }
    }
}

/// What the host did with an action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionOutcome {
    /// Done at once.
    Done,
    /// A latent action that cannot finish now: a non-`Async` caller yields to the next tick
    /// (`Yield_t`, `main-loop.md` vector 27).
    Yield,
    /// A **latent** action (`CMacroLatentID::BeginLatent`, T09-073): the host has opened (or
    /// re-opened) the latent slot keyed by this entity, and a non-`Async` caller suspends until
    /// the host reports the slot ended ([`MacroHost::advance`] returning the key, or
    /// [`MacroRuntime::end_latent`]). Beginning a latent slot first **ends** whoever still waits
    /// on it, exactly like the original's `BeginLatent` calling `EndLatent` before it records the
    /// new waiter, so a second `PlayAnimWait` on a mover wakes the first caller at once. An
    /// `Async` caller does not wait, but still takes (and so ends the previous holder of) the
    /// slot, because the original runs the action in a thread of its own that does exactly that.
    Latent(EntityId),
    /// Not known to the host: counted, then treated as done.
    Unsupported,
}

/// Everything a script does to the world outside the interpreter (module docs).
pub trait MacroHost {
    /// `Action target.name(args)`.
    fn action(&mut self, target: &MacroValue, name: &str, args: &[MacroValue]) -> ActionOutcome;
    /// `Send event object.name`.
    fn send_event(&mut self, object: Option<EntityId>, name: &str);
    /// `target.name(args)` as a value; `None` when the host does not know the call.
    fn call(&mut self, target: &MacroValue, name: &str, args: &[MacroValue]) -> Option<MacroValue>;
    /// The runtime's clock reached `tick` (called before anything runs at that tick, and again
    /// each time the runtime settles): the host runs whatever timers of its own are due (an
    /// entity's pending think, `CStateManager::SetNextThink`) and returns the latent slots they
    /// ended ([`ActionOutcome::Latent`]), in order. The default host has no timers.
    fn advance(&mut self, _tick: u64) -> Vec<EntityId> {
        Vec::new()
    }
    /// The latent slots the last [`ActionOutcome::Latent`] action began besides the one it
    /// returned (a group: every member begins its own, only the last resumes the caller), so
    /// that whoever held them is ended at once.
    fn superseded(&mut self) -> Vec<EntityId> {
        Vec::new()
    }
    /// Whether `object` has raised `event` and cannot raise it again (T09-181: a one-shot
    /// detector that has reported and was not recharged).
    fn never_raises_again(&mut self, _object: EntityId, _event: &str) -> bool {
        false
    }
    /// Whether `entity` has been destroyed: a handle to it no longer resolves, so it compares
    /// equal to `NULL` (T09-172: the scripts of a boss arena guard every action of a crew that
    /// may be dead with `This Eq NULL`). The default host destroys nothing.
    fn is_gone(&self, _entity: EntityId) -> bool {
        false
    }
    /// What the log calls `entity` (T09-864).
    fn name_of(&self, entity: EntityId) -> String {
        format!("#{}", entity.index())
    }
}

/// Where a thread's code starts: a function body or one of its handlers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Root {
    function: usize,
    handler: Option<usize>,
}

/// The next member of a `foreach`'s group from place `from` on, and its place: one that is gone when
/// its turn comes is passed over (T09-272).
fn next_member(items: &[EntityId], from: usize, host: &dyn MacroHost) -> Option<(usize, EntityId)> {
    (from..items.len())
        .map(|at| (at, items[at]))
        .find(|&(_, member)| !host.is_gone(member))
}

/// How to get from a block to one of its statement's nested blocks: the statement index and which
/// nested block (an `If` clause index, [`ELSE`] for the bare else, `0` for loop/plain bodies, and
/// from `1` on the handlers of a block that has its own).
type Step = (usize, usize);
const ELSE: usize = usize::MAX;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
enum FrameKind {
    Plain,
    Foreach {
        var: String,
        items: Vec<EntityId>,
        next: usize,
    },
    For,
    /// A block with handlers of its own, which end when the thread leaves it.
    Handled,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Frame {
    step: Option<Step>,
    pc: usize,
    kind: FrameKind,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
enum ThreadState {
    /// In the think queue (or running).
    Scheduled,
    /// Waiting for a condition.
    Waiting(BoolExpr, Arm),
    /// Waiting for the thread of a `Run`, or of a script's `StartFunction`, to finish.
    Joined(u32),
    /// Suspended on a host latent slot ([`ActionOutcome::Latent`]).
    Latent(EntityId),
    /// `Wait (False)` or an unsupported wait: never resumes.
    Parked,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Thread {
    instance: usize,
    root: Root,
    frames: Vec<Frame>,
    state: ThreadState,
    /// `This` of the thread (module docs).
    this: EntityId,
    /// The thread's own variables (module docs).
    locals: BTreeMap<String, MacroValue>,
}

/// Where a statement or a condition runs: the instance, the thread (whose own variables it sees
/// first) and `This`. A handler's condition runs in the thread of the run that armed it; once
/// that thread is gone it sees the instance's variables only.
#[derive(Clone, Copy, Debug)]
struct Scope {
    instance: usize,
    thread: u32,
    this: EntityId,
}

/// The state of one condition node (mirrors the [`BoolExpr`] tree).
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Arm {
    start: u64,
    count: i64,
    /// `(a) and then (b)`: `a` has been.
    phase: bool,
    /// An event or a time that has been heard, which is not heard again until it is armed anew.
    heard: bool,
    /// `event all(…)`: for each listed event, the objects that have raised it.
    seen: Vec<Vec<EntityId>>,
    children: Vec<Arm>,
    /// The condition of a `Wait` statement, not of a handler.
    in_wait: bool,
}

impl Arm {
    fn new(expr: &BoolExpr, now: u64) -> Self {
        let children = match expr {
            BoolExpr::Every(a) | BoolExpr::Not(a) => vec![Self::new(a, now)],
            BoolExpr::Counter { inner, .. } => vec![Self::new(inner, now)],
            BoolExpr::Or(a, b) | BoolExpr::And(a, b) | BoolExpr::AndThen(a, b) => {
                vec![Self::new(a, now), Self::new(b, now)]
            }
            _ => Vec::new(),
        };
        let seen = match expr {
            BoolExpr::Event { events, .. } => vec![Vec::new(); events.len()],
            _ => Vec::new(),
        };
        Self {
            start: now,
            count: 0,
            phase: false,
            heard: false,
            seen,
            children,
            in_wait: false,
        }
    }

    /// Listen again for what `expr` has heard: its events and times begin anew. A count begins at
    /// zero (what it counts was armed again by the last time), and an `and then` remembers that its
    /// first part has been.
    fn rearm(&mut self, expr: &BoolExpr, now: u64) {
        match expr {
            BoolExpr::Event { .. } | BoolExpr::Time(_) => {
                self.start = now;
                self.heard = false;
                self.seen.iter_mut().for_each(Vec::clear);
            }
            BoolExpr::Counter { .. } => self.count = 0,
            BoolExpr::Every(a) | BoolExpr::Not(a) => self.children[0].rearm(a, now),
            BoolExpr::Or(a, b) | BoolExpr::And(a, b) | BoolExpr::AndThen(a, b) => {
                self.children[0].rearm(a, now);
                self.children[1].rearm(b, now);
            }
            _ => {}
        }
    }

    /// Whether `expr` can never fire again unless it is armed anew.
    fn is_spent(&self, expr: &BoolExpr) -> bool {
        match expr {
            BoolExpr::Event { .. } | BoolExpr::Time(_) => self.heard,
            BoolExpr::Counter { count, .. } => self.count >= (*count).max(1),
            BoolExpr::Or(a, b) => self.children[0].is_spent(a) && self.children[1].is_spent(b),
            BoolExpr::And(a, b) => self.children[0].is_spent(a) || self.children[1].is_spent(b),
            BoolExpr::False => true,
            _ => false,
        }
    }
}

/// An input a condition is fed.
#[derive(Clone, Copy, Debug)]
enum Input<'e> {
    Event {
        name: &'e str,
        object: Option<EntityId>,
    },
    Tick,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct HandlerSlot {
    instance: usize,
    function: usize,
    handler: usize,
    /// The thread of the function run that armed it.
    owner: u32,
    /// `This` of that run, which the handler's threads take.
    this: EntityId,
    /// The condition with a top-level `every` stripped.
    condition: BoolExpr,
    repeat: bool,
    /// Whether the function's body waits somewhere, so that its handlers end with its thread
    /// even without `every` ([`MacroRuntime::finish`]).
    #[serde(default)]
    ends_with_thread: bool,
    arm: Arm,
    active: bool,
    /// Set for a handler of a block inside the function's code (T09-863).
    #[serde(default)]
    inner: Option<InnerHandler>,
}

/// Where the code of a block's own handler is, and how long it is heard.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct InnerHandler {
    root: Root,
    /// From the root's code to the handler's.
    steps: Vec<Step>,
    /// How many blocks the thread that armed it is in while it is heard.
    depth: usize,
}

/// Every condition written in `block`, its nested blocks and their handlers.
fn conditions_of<'a>(block: &'a MacroBlock, out: &mut Vec<&'a BoolExpr>) {
    for statement in &block.statements {
        match statement {
            MacroStatement::Wait(condition) => out.push(condition),
            MacroStatement::If { clauses, otherwise } => {
                for (condition, body) in clauses {
                    out.push(condition);
                    conditions_of(body, out);
                }
                if let Some(body) = otherwise {
                    conditions_of(body, out);
                }
            }
            MacroStatement::Foreach { body, .. }
            | MacroStatement::For { body, .. }
            | MacroStatement::Block(body) => conditions_of(body, out),
            MacroStatement::HandledBlock { body, handlers } => {
                conditions_of(body, out);
                for handler in handlers {
                    out.push(&handler.condition);
                    conditions_of(&handler.body, out);
                }
            }
            _ => {}
        }
    }
}

/// Whether a block waits: a `Wait`, or a `Run` or `StartFunction` that the caller waits for,
/// anywhere in it.
fn block_waits(block: &MacroBlock) -> bool {
    block.statements.iter().any(|s| match s {
        MacroStatement::Wait(_) => true,
        MacroStatement::Action {
            name,
            is_async: false,
            ..
        } => name == "StartFunction",
        MacroStatement::Run {
            is_async: false, ..
        } => true,
        MacroStatement::Block(b) | MacroStatement::HandledBlock { body: b, .. } => block_waits(b),
        MacroStatement::If { clauses, otherwise } => {
            clauses.iter().any(|(_, b)| block_waits(b))
                || otherwise.as_ref().is_some_and(block_waits)
        }
        MacroStatement::Foreach { body, .. } | MacroStatement::For { body, .. } => {
            block_waits(body)
        }
        _ => false,
    })
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Instance {
    entity: EntityId,
    program: Arc<MacroProgram>,
    function: String,
    /// The instance's own variables (module docs): its bindings and its `global var`s.
    vars: BTreeMap<String, MacroValue>,
    /// Whether the boot starts [`Self::function`] (`CMacroEntity.4`); an instance without it
    /// waits for a script's `StartFunction`.
    auto_start: bool,
    /// The last value any of its threads gave a variable of its own, by name: only for
    /// [`MacroRuntime::variable`] (tests and diagnostics), never read by a script.
    last_local: BTreeMap<String, MacroValue>,
    /// T08-165: the functions of it that have run or run now.
    #[serde(default)]
    started: BTreeSet<String>,
}

/// The macro interpreter of one level (module docs).
#[derive(Default, Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MacroRuntime {
    tick_hz: u32,
    tick: u64,
    remainder: TickRemainder,
    instances: Vec<Instance>,
    threads: BTreeMap<u32, Thread>,
    next_thread: u32,
    handlers: Vec<HandlerSlot>,
    queue: ThinkQueue,
    /// Who holds each host latent slot ([`ActionOutcome::Latent`]): one holder per slot.
    latents: BTreeMap<EntityId, Waiter>,
    booted: bool,
    unsupported: BTreeMap<String, usize>,
    /// Calls made on a group (T09-256), by name: answered with nothing, as the original does.
    group_calls: BTreeMap<String, usize>,
    executed: usize,
    /// How deep the running `Send` statements are inside each other (module docs). Never saved:
    /// no thread runs while a game is saved.
    #[serde(skip)]
    send_depth: u32,
    /// The sends whose waiting threads already ran inside the `Send` and whose copy has not come
    /// back from the host yet, `(event, object)` in the order they were sent
    /// ([`Self::deliver_event`]).
    inline_sends: Vec<(String, EntityId)>,
    /// T08-126: the most players there were at once since the boot (0: not looked at yet), see
    /// [`Self::count_players_again`].
    players_seen: u32,
    /// T08-165: the players there were at the boot are the baseline, none at all on a server that waits for its first one.
    #[serde(default)]
    players_looked_at: bool,
}

/// Who waits on a latent slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Waiter {
    /// A script thread (a non-`Async` action).
    Thread(u32),
    /// The hidden thread an `Async` action runs in: nothing to resume.
    Async,
}

fn key(thread: u32) -> EntityId {
    EntityId::new(thread, 0)
}

/// The block reached from `root` by `steps`.
fn resolve<'p>(program: &'p MacroProgram, root: Root, steps: &[Step]) -> Option<&'p MacroBlock> {
    let function = program.functions.get(root.function)?;
    let mut block = match root.handler {
        None => &function.body,
        Some(h) => &function.handlers.get(h)?.body,
    };
    for &(index, which) in steps {
        block = match block.statements.get(index)? {
            MacroStatement::If { clauses, otherwise } => {
                if which == ELSE {
                    otherwise.as_ref()?
                } else {
                    &clauses.get(which)?.1
                }
            }
            MacroStatement::Foreach { body, .. } | MacroStatement::For { body, .. } => body,
            MacroStatement::Block(b) => b,
            MacroStatement::HandledBlock { body, handlers } => match which.checked_sub(1) {
                None => body,
                Some(h) => &handlers.get(h)?.body,
            },
            _ => return None,
        };
    }
    Some(block)
}

fn kind_name(expr: &BoolExpr) -> &'static str {
    match expr {
        BoolExpr::Event { .. } => "event",
        BoolExpr::Time(_) => "time",
        BoolExpr::Every(_) => "every",
        BoolExpr::Counter { .. } => "times",
        BoolExpr::True => "True",
        BoolExpr::False => "False",
        BoolExpr::Compare { .. } => "comparison",
        BoolExpr::Or(..) => "or",
        BoolExpr::And(..) => "and",
        BoolExpr::AndThen(..) => "and then",
        BoolExpr::Not(_) => "not",
        BoolExpr::Object(_) => "object",
    }
}

/// T08-126: the name a function's copy that only counts the players again begins with ([`MacroRuntime::count_players_again`]).
const COUNT_AGAIN: &str = "\u{1}count again: ";

/// The actions that make something from a spawner.
const SPAWN_ACTIONS: [&str; 5] = [
    "SpawnGroup",
    "RespawnByGroup",
    "SpawnSimple",
    "SpawnMaintainGroup",
    "SpawnOne",
];

/// T08-165: `SpawnGroup` in a count that runs again: only a spawner that nothing has started yet starts. A second
/// `SpawnGroup` on one that has would make its next group, a craft more than there are players.
pub(crate) const SPAWN_GROUP_ONCE: &str = "\u{1}SpawnGroup once";

/// What a function does with the players ([`counting`]).
#[derive(Default)]
struct Counting {
    /// The variable that names the chapter the players are asked for in (`GetAllPlayersInRange(Chapter, range)`).
    chapter_var: Option<String>,
    /// It asks for all the players of the level (`GetAllPlayersInRange()`, T08-165).
    everybody: bool,
    /// It takes the number of members of a group (`macGetMembersCount`).
    counts: bool,
    /// It starts a spawner.
    spawns: bool,
}

/// Whether `block` asks for the players of a chapter or of the level, counts them and starts spawners.
fn counting(block: &MacroBlock, found: &mut Counting) {
    for statement in &block.statements {
        match statement {
            MacroStatement::Assign {
                value: ObjExpr::Call { name, args, .. },
                ..
            } => match (name.as_str(), args.first()) {
                ("GetAllPlayersInRange", Some(MacroVariant::Var(chapter))) => {
                    found.chapter_var.get_or_insert_with(|| chapter.clone());
                }
                ("GetAllPlayersInRange", None) => found.everybody = true,
                ("macGetMembersCount", _) => found.counts = true,
                _ => {}
            },
            MacroStatement::Action { name, .. } if SPAWN_ACTIONS.contains(&name.as_str()) => {
                found.spawns = true;
            }
            MacroStatement::If {
                clauses, otherwise, ..
            } => {
                for (_, body) in clauses {
                    counting(body, found);
                }
                if let Some(body) = otherwise {
                    counting(body, found);
                }
            }
            MacroStatement::Foreach { body, .. }
            | MacroStatement::For { body, .. }
            | MacroStatement::Block(body)
            | MacroStatement::HandledBlock { body, .. } => counting(body, found),
            _ => {}
        }
    }
}

/// Every `SpawnGroup` of `block` becomes a [`SPAWN_GROUP_ONCE`].
fn spawn_groups_once(block: &mut MacroBlock) {
    for statement in &mut block.statements {
        match statement {
            MacroStatement::Action { name, .. } if name == "SpawnGroup" => {
                *name = SPAWN_GROUP_ONCE.to_string();
            }
            MacroStatement::If {
                clauses, otherwise, ..
            } => {
                for (_, body) in clauses {
                    spawn_groups_once(body);
                }
                if let Some(body) = otherwise {
                    spawn_groups_once(body);
                }
            }
            MacroStatement::Foreach { body, .. }
            | MacroStatement::For { body, .. }
            | MacroStatement::Block(body)
            | MacroStatement::HandledBlock { body, .. } => spawn_groups_once(body),
            _ => {}
        }
    }
}

/// `function` cut before its first wait for anything but time, with no handlers: what it does before it settles down
/// to wait for the chapter's end. `None` when that part does not count the players and start spawners.
fn counting_prefix(function: &MacroFunction) -> Option<MacroFunction> {
    let cut = function
        .body
        .statements
        .iter()
        .position(|s| matches!(s, MacroStatement::Wait(c) if !matches!(c, BoolExpr::Time(_))))
        .unwrap_or(function.body.statements.len());
    let mut body = MacroBlock {
        id: function.body.id,
        statements: function.body.statements[..cut].to_vec(),
    };
    let mut found = Counting::default();
    counting(&body, &mut found);
    if found.chapter_var.is_none() {
        // T08-165: such a function goes on after the craft are made, in `5_2` with a function that watches them all: that
        // one runs already.
        let last = body.statements.iter().rposition(|s| {
            let mut one = Counting::default();
            let alone = MacroBlock {
                id: function.body.id,
                statements: vec![s.clone()],
            };
            counting(&alone, &mut one);
            one.spawns
        });
        body.statements.truncate(last.map_or(0, |k| k + 1));
    }
    spawn_groups_once(&mut body);
    let asks = found.chapter_var.is_some() || found.everybody;
    (found.counts && found.spawns && asks).then(|| MacroFunction {
        name: format!("{COUNT_AGAIN}{}", function.name),
        class: function.class.clone(),
        body,
        handlers: Vec::new(),
    })
}

/// One instance for a tool: its function, the entities its variables name, its program as debug text.
pub type ProgramText = (String, Vec<(String, EntityId)>, String);

impl MacroRuntime {
    /// An empty runtime at tick 0, converting delays at `tick_hz` ticks per second.
    #[must_use]
    pub fn new(tick_hz: u32) -> Self {
        Self {
            tick_hz: tick_hz.max(1),
            tick: 0,
            remainder: TickRemainder::default(),
            instances: Vec::new(),
            threads: BTreeMap::new(),
            next_thread: 0,
            handlers: Vec::new(),
            queue: ThinkQueue::new(),
            latents: BTreeMap::new(),
            booted: false,
            unsupported: BTreeMap::new(),
            group_calls: BTreeMap::new(),
            executed: 0,
            send_depth: 0,
            inline_sends: Vec::new(),
            players_seen: 0,
            players_looked_at: false,
        }
    }

    /// Add one macro entity: `entity` is `This`, `function` the function it runs (a name its
    /// program does not have makes the instance inert, `wld-macro.md`'s 23 such entities), and
    /// `vars` its bindings.
    pub fn add_instance(
        &mut self,
        entity: EntityId,
        program: Arc<MacroProgram>,
        function: &str,
        vars: BTreeMap<String, MacroValue>,
    ) {
        self.add_instance_with_auto_start(entity, program, function, vars, true);
    }

    /// [`Self::add_instance`], saying whether the boot starts its function (`CMacroEntity.4`,
    /// set in 801 of the retail data's 1,094 macro entities): `false` leaves the instance idle
    /// until a script's `Action Entity.StartFunction("Name")` starts one of its functions.
    pub fn add_instance_with_auto_start(
        &mut self,
        entity: EntityId,
        program: Arc<MacroProgram>,
        function: &str,
        vars: BTreeMap<String, MacroValue>,
        auto_start: bool,
    ) {
        self.instances.push(Instance {
            entity,
            program,
            function: function.to_string(),
            vars,
            auto_start,
            last_local: BTreeMap::new(),
            started: BTreeSet::new(),
        });
    }

    /// The level macro entity whose `This` is `entity`, if there is one.
    fn instance_of(&self, entity: EntityId) -> Option<usize> {
        self.instances.iter().position(|i| i.entity == entity)
    }

    /// The scope of thread `id`, if it is alive.
    fn scope_of(&self, id: u32) -> Option<Scope> {
        self.threads.get(&id).map(|t| Scope {
            instance: t.instance,
            thread: id,
            this: t.this,
        })
    }

    /// The value of variable `name` as `scope` sees it: the thread's own, then the instance's
    /// (module docs).
    fn read(&self, scope: Scope, name: &str) -> Option<&MacroValue> {
        self.threads
            .get(&scope.thread)
            .and_then(|t| t.locals.get(name))
            .or_else(|| self.instances[scope.instance].vars.get(name))
    }

    /// An assignment: to the instance when it has the name, otherwise to the thread.
    fn assign(&mut self, scope: Scope, var: String, value: MacroValue) {
        if let Some(slot) = self.instances[scope.instance].vars.get_mut(&var) {
            *slot = value;
        } else {
            self.assign_local(scope, var, value);
        }
    }

    /// A `foreach` variable: to the thread when it has the name, else to the instance when that
    /// has it, else to the thread.
    fn assign_loop(&mut self, scope: Scope, var: String, value: MacroValue) {
        let thread_has = self
            .threads
            .get(&scope.thread)
            .is_some_and(|t| t.locals.contains_key(&var));
        if thread_has {
            self.assign_local(scope, var, value);
        } else {
            self.assign(scope, var, value);
        }
    }

    fn assign_local(&mut self, scope: Scope, var: String, value: MacroValue) {
        self.instances[scope.instance]
            .last_local
            .insert(var.clone(), value.clone());
        if let Some(t) = self.threads.get_mut(&scope.thread) {
            t.locals.insert(var, value);
        }
    }

    /// How many instances were added.
    #[must_use]
    pub fn instance_count(&self) -> usize {
        self.instances.len()
    }

    /// For tools (T07-098): each instance's function, the entities its variables name (by variable name, the members of a group one by one) and its program as
    /// debug text, to find which scripts use an entity.
    #[must_use]
    pub fn program_texts(&self) -> Vec<ProgramText> {
        self.instances
            .iter()
            .map(|i| {
                let vars = i
                    .vars
                    .iter()
                    .flat_map(|(name, v)| {
                        let named: Vec<EntityId> = match v {
                            MacroValue::Entity(e) if !e.is_null() => vec![*e],
                            MacroValue::Entities(list) => list.clone(),
                            _ => Vec::new(),
                        };
                        named.into_iter().map(|e| (name.clone(), e))
                    })
                    .collect();
                (i.function.clone(), vars, format!("{:#?}", i.program))
            })
            .collect()
    }

    /// For tools (T07-100): each instance's entity, function, own variables and program, to walk the tree of what its script
    /// does and after what.
    pub fn programs(
        &self,
    ) -> impl Iterator<Item = (EntityId, &str, &BTreeMap<String, MacroValue>, &MacroProgram)> + '_
    {
        self.instances
            .iter()
            .map(|i| (i.entity, i.function.as_str(), &i.vars, &*i.program))
    }

    /// The current tick.
    #[must_use]
    pub const fn tick(&self) -> u64 {
        self.tick
    }

    /// Live threads (running, sleeping or waiting).
    #[must_use]
    pub fn thread_count(&self) -> usize {
        self.threads.len()
    }

    /// Pending think-queue entries (sleeping or yielded threads).
    #[must_use]
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// The length of every collection the interpreter keeps, and the next thread number, for a measurement of what only grows
    /// (T03-108).
    #[must_use]
    pub fn sizes(&self) -> Vec<(&'static str, usize)> {
        vec![
            ("macro instances", self.instances.len()),
            ("macro threads", self.threads.len()),
            ("macro handlers", self.handlers.len()),
            ("macro think queue", self.queue.len()),
            ("macro latents", self.latents.len()),
            ("macro unsupported", self.unsupported.len()),
            ("macro group calls", self.group_calls.len()),
            ("macro inline sends", self.inline_sends.len()),
            ("macro next thread number", self.next_thread as usize),
        ]
    }

    /// Statements executed so far.
    #[must_use]
    pub const fn executed(&self) -> usize {
        self.executed
    }

    /// Whether [`Self::boot`] has run.
    #[must_use]
    pub const fn booted(&self) -> bool {
        self.booted
    }

    /// Every unsupported command met so far, by kind (`"Action SpawnSimple"`, `"Call macRnd"`,
    /// `"Condition every"`, …), with how often (module docs).
    #[must_use]
    pub fn unsupported(&self) -> &BTreeMap<String, usize> {
        &self.unsupported
    }

    /// The calls scripts made on a group of entities, by name, and how often. The original gives
    /// no answer to such a call (module docs), so neither does this.
    #[must_use]
    pub fn group_calls(&self) -> &BTreeMap<String, usize> {
        &self.group_calls
    }

    /// The events the scripts listen for right now, as `(object, event name)`, from every waiting
    /// thread and every armed handler: what a level is still waiting to happen (tests and
    /// tools). Objects that are not a plain variable or `This` are left out.
    #[must_use]
    pub fn awaited_events(&self) -> Vec<(EntityId, String)> {
        let waits = self.threads.iter().filter_map(|(&id, t)| match &t.state {
            ThreadState::Waiting(expr, _) => Some((self.scope_of(id)?, expr)),
            _ => None,
        });
        let handlers = self.handlers.iter().filter(|h| h.active).map(|h| {
            let scope = Scope {
                instance: h.instance,
                thread: h.owner,
                this: h.this,
            };
            (scope, &h.condition)
        });
        let mut out = Vec::new();
        for (scope, expr) in waits.chain(handlers) {
            self.awaited(expr, scope, &mut out);
        }
        out.sort();
        out.dedup();
        out
    }

    /// Every event any function of any script waits for anywhere in its code, as `(script, object,
    /// event name)`, whether or not it is listened for now (tests and tools). Only objects that
    /// are a variable the script starts with, or the script itself, are known before it runs.
    #[must_use]
    pub fn events_named(&self) -> Vec<(EntityId, EntityId, String)> {
        let mut out = Vec::new();
        for (instance, i) in self.instances.iter().enumerate() {
            let scope = Scope {
                instance,
                // No thread has this number: only the script's own variables are seen.
                thread: u32::MAX,
                this: i.entity,
            };
            let mut conditions = Vec::new();
            for function in &i.program.functions {
                conditions_of(&function.body, &mut conditions);
                for handler in &function.handlers {
                    conditions.push(&handler.condition);
                    conditions_of(&handler.body, &mut conditions);
                }
            }
            let mut events = Vec::new();
            for condition in conditions {
                self.awaited(condition, scope, &mut events);
            }
            out.extend(events.into_iter().map(|(o, name)| (i.entity, o, name)));
        }
        out.sort();
        out.dedup();
        out
    }

    /// Collect the events `expr` names into `out` ([`Self::awaited_events`]).
    fn awaited(&self, expr: &BoolExpr, scope: Scope, out: &mut Vec<(EntityId, String)>) {
        match expr {
            BoolExpr::Event { events, .. } => {
                for (object, name) in events {
                    let objects = match object {
                        ObjExpr::This => vec![scope.this],
                        ObjExpr::Var(v) => self
                            .read(scope, v)
                            .map(MacroValue::entities)
                            .unwrap_or_default(),
                        _ => Vec::new(),
                    };
                    out.extend(objects.into_iter().map(|o| (o, name.clone())));
                }
            }
            BoolExpr::Every(a) | BoolExpr::Not(a) | BoolExpr::Counter { inner: a, .. } => {
                self.awaited(a, scope, out);
            }
            BoolExpr::Or(a, b) | BoolExpr::And(a, b) | BoolExpr::AndThen(a, b) => {
                self.awaited(a, scope, out);
                self.awaited(b, scope, out);
            }
            _ => {}
        }
    }

    /// Variable `name` of instance `index` (tests and diagnostics): the instance's own (a binding
    /// or a `global var`), else the last value one of its threads gave a variable of that name
    /// of its own (module docs).
    #[must_use]
    pub fn variable(&self, index: usize, name: &str) -> Option<&MacroValue> {
        let instance = self.instances.get(index)?;
        instance
            .vars
            .get(name)
            .or_else(|| instance.last_local.get(name))
    }

    fn count(&mut self, what: String) {
        *self.unsupported.entry(what).or_insert(0) += 1;
    }

    /// T08-126: more players are in the game than were when the scripts counted them. A level's script that
    /// decides once, from the number of players in a chapter, how many vehicles it makes (`6_5`'s helicopters, `7_1`'s
    /// aircraft, `7_4`'s balls: `GetAllPlayersInRange(Chapter, range)`, `macGetMembersCount`, then
    /// `RespawnByGroup` on the group for that number) counts the players again for the one who came in later, so that
    /// he has a vehicle too. In the original a player only comes in at the start of a level, so it never counts again:
    /// this is a stand-in. Only the part of the function up to its first wait for something other than time runs
    /// again (the handlers and later waits of the script are not armed twice), a group already running is not
    /// started twice, and only while `chapter_running` says the chapter the script counts in is the one being played.
    /// `1_4`, `3_4`, `5_1` and `5_2` count everybody in the level, once when a chapter starts the function (T08-165): one that
    /// has run counts again as well, whatever chapter is played, and a spawner that has been started is left alone.
    /// `players` is the number of players now; the first call after the boot only takes it as the baseline. Returns
    /// how many scripts were started.
    pub fn count_players_again(
        &mut self,
        players: usize,
        chapter_running: &dyn Fn(EntityId) -> bool,
    ) -> usize {
        if !self.booted {
            return 0;
        }
        let players = u32::try_from(players).unwrap_or(u32::MAX);
        if self.players_seen == 0 && !self.players_looked_at {
            self.players_seen = players;
            self.players_looked_at = true;
            return 0;
        }
        if players <= self.players_seen {
            return 0;
        }
        self.players_seen = players;
        let mut started = 0;
        for i in 0..self.instances.len() {
            let program = Arc::clone(&self.instances[i].program);
            for f in &program.functions {
                if f.name.starts_with(COUNT_AGAIN) {
                    continue;
                }
                let mut found = Counting::default();
                counting(&f.body, &mut found);
                if !found.counts || !found.spawns {
                    continue;
                }
                let instance = &self.instances[i];
                let due = match found.chapter_var {
                    Some(chapter) => instance
                        .vars
                        .get(&chapter)
                        .and_then(MacroValue::entity)
                        .is_some_and(chapter_running),
                    None => found.everybody && instance.started.contains(&f.name),
                };
                if !due {
                    continue;
                }
                let Some(copy) = counting_prefix(f) else {
                    continue;
                };
                let name = copy.name.clone();
                if self.instances[i].program.function(&name).is_none() {
                    let mut with_copy = (*self.instances[i].program).clone();
                    with_copy.functions.push(copy);
                    self.instances[i].program = Arc::new(with_copy);
                }
                let this = self.instances[i].entity;
                if self.start_function(i, &name, this).is_some() {
                    started += 1;
                }
            }
        }
        started
    }

    /// Chapter boot (module docs): start every instance's function once, in order, and run each
    /// until it blocks. A second call does nothing.
    pub fn boot(&mut self, host: &mut dyn MacroHost) {
        if self.booted {
            return;
        }
        self.booted = true;
        for i in 0..self.instances.len() {
            if !self.instances[i].auto_start {
                continue;
            }
            let name = self.instances[i].function.clone();
            let this = self.instances[i].entity;
            if self.start_function(i, &name, this).is_none() {
                self.count(format!("Function {name} (not in the program)"));
            }
        }
        self.run_due(host);
    }

    /// `Action Macro.StartFunction("Name"[, Object])` on macro entities: each target starts its
    /// program's function `Name` as a new thread of its own instance, with `This` = `Object` when
    /// the argument is given (a `NULL` one included) and the target itself otherwise (the
    /// standard-behaviour macros of the retail levels are started this way for each spawnee).
    /// Returns the last thread started, which a non-`Async` action waits for (T09-862: each start
    /// takes the caller's wait over, so the last of a group's is the one that ends it). `None`
    /// when nothing started: a target is not a macro entity, or the name is missing or no
    /// function of its program, so the caller counts the action as unsupported.
    fn start_function_action(&mut self, target: &MacroValue, args: &[MacroValue]) -> Option<u32> {
        let function = args.first().and_then(MacroValue::as_str)?.to_string();
        let targets = target
            .entities()
            .into_iter()
            .map(|e| self.instance_of(e))
            .collect::<Option<Vec<usize>>>()?;
        let mut last = None;
        for t in targets {
            let this = match args.get(1) {
                Some(v) => v.entity().unwrap_or(EntityId::NULL),
                None => self.instances[t].entity,
            };
            last = self.start_function(t, &function, this).or(last);
        }
        last
    }

    /// Start `function` of instance `index` as a new thread with `This` = `this` (arming its
    /// handlers); `None` if the program has no such function or the thread limit is reached.
    fn start_function(&mut self, index: usize, function: &str, this: EntityId) -> Option<u32> {
        let program = Arc::clone(&self.instances.get(index)?.program);
        let f = program.functions.iter().position(|f| f.name == function)?;
        if self.threads.len() >= MAX_THREADS {
            self.count("Run (thread limit)".to_string());
            return None;
        }
        let owner = Scope {
            instance: index,
            thread: self.next_thread,
            this,
        };
        let ends_with_thread = block_waits(&program.functions[f].body);
        for (h, handler) in program.functions[f].handlers.iter().enumerate() {
            self.arm_handler(owner, handler, (f, h), ends_with_thread, None);
        }
        if !self.instances[index].started.contains(function) {
            self.instances[index].started.insert(function.to_owned());
        }
        Some(self.spawn(
            index,
            Root {
                function: f,
                handler: None,
            },
            this,
        ))
    }

    /// Listen for `handler`'s condition from now on, for the thread of `owner`: handler `place`
    /// (function, handler) of its program, or the one `inner` finds.
    fn arm_handler(
        &mut self,
        owner: Scope,
        handler: &MacroHandler,
        place: (usize, usize),
        ends_with_thread: bool,
        inner: Option<InnerHandler>,
    ) {
        let (condition, repeat) = match &handler.condition {
            BoolExpr::Every(inner) => ((**inner).clone(), true),
            other => (other.clone(), false),
        };
        let arm = Arm::new(&condition, self.tick);
        self.handlers.push(HandlerSlot {
            instance: owner.instance,
            function: place.0,
            handler: place.1,
            owner: owner.thread,
            this: owner.this,
            condition,
            repeat,
            ends_with_thread,
            arm,
            active: true,
            inner,
        });
    }

    /// Thread `owner` left a block with handlers of its own and is in `depth` blocks now: the
    /// handlers of the blocks further in are heard no more.
    fn drop_inner_handlers(&mut self, owner: u32, depth: usize) {
        self.handlers
            .retain(|h| h.owner != owner || h.inner.as_ref().is_none_or(|i| i.depth <= depth));
    }

    /// A new thread of `instance`, with no variables of its own (module docs).
    fn spawn(&mut self, instance: usize, root: Root, this: EntityId) -> u32 {
        let id = self.next_thread;
        self.next_thread = self.next_thread.wrapping_add(1);
        self.threads.insert(
            id,
            Thread {
                instance,
                root,
                frames: vec![Frame {
                    step: None,
                    pc: 0,
                    kind: FrameKind::Plain,
                }],
                state: ThreadState::Scheduled,
                this,
                locals: BTreeMap::new(),
            },
        );
        self.queue.set(key(id), self.tick, 0);
        id
    }

    /// Advance the clock by `dt` seconds (`ss2_sim::due_tick_after`, the same conversion
    /// `crate::triggers::TriggerRouter::think` uses), poll every waiting condition once, then run
    /// every thread that is due, earliest first, FIFO on ties.
    pub fn think(&mut self, dt: f32, host: &mut dyn MacroHost) {
        self.tick = self.remainder.advance(self.tick, dt, self.tick_hz);
        self.feed(Input::Tick, host);
        self.run_due(host);
    }

    /// A named event was delivered (`crate::triggers::GameEvent::Named`): feed it to every armed
    /// handler and waiting condition, then run whatever it woke. The copy of an event a script
    /// sent itself (T09-857) is fed to the handlers only: the threads waiting for it ran inside
    /// the `Send` already, and one that began waiting later must not hear it.
    pub fn deliver_event(
        &mut self,
        name: &str,
        object: Option<EntityId>,
        host: &mut dyn MacroHost,
    ) {
        let own_send = object.and_then(|o| {
            let at = self
                .inline_sends
                .iter()
                .position(|(n, sender)| n == name && *sender == o)?;
            self.inline_sends.remove(at);
            Some(())
        });
        let input = Input::Event { name, object };
        if own_send.is_none() {
            for id in self.feed_waiting(input, host) {
                self.queue.set(key(id), self.tick, 0);
            }
        }
        self.feed_handlers(input, host);
        self.run_due(host);
    }

    fn feed(&mut self, input: Input<'_>, host: &mut dyn MacroHost) {
        for id in self.feed_waiting(input, host) {
            self.queue.set(key(id), self.tick, 0);
        }
        self.feed_handlers(input, host);
    }

    /// The `Send` statement of thread `sender` (T09-857, module docs): the host takes the event
    /// on, then the threads waiting for it run on before the sender's next statement.
    fn send_event(&mut self, object: Option<EntityId>, event: &str, host: &mut dyn MacroHost) {
        host.send_event(object, event);
        let Some(object) = object else {
            return;
        };
        if self.send_depth >= MAX_SEND_DEPTH {
            self.count("Send (nested too deep, woken after the sender)".to_string());
            return;
        }
        if self.inline_sends.len() >= MAX_INLINE_SENDS {
            self.inline_sends.remove(0);
        }
        self.inline_sends.push((event.to_string(), object));
        let input = Input::Event {
            name: event,
            object: Some(object),
        };
        let woken = self.feed_waiting(input, host);
        self.send_depth += 1;
        for id in woken {
            // A thread an earlier one of them ended (`ExitAllThreads`) is gone.
            if self
                .threads
                .get(&id)
                .is_some_and(|t| matches!(t.state, ThreadState::Scheduled))
            {
                self.run_thread(id, host);
            }
        }
        self.send_depth -= 1;
    }

    /// Feed `input` to every waiting thread (in thread order); the ones whose condition fired are
    /// returned, state `Scheduled`, for the caller to queue or run.
    fn feed_waiting(&mut self, input: Input<'_>, host: &mut dyn MacroHost) -> Vec<u32> {
        let mut woken = Vec::new();
        let waiting: Vec<u32> = self
            .threads
            .iter()
            .filter(|(_, t)| matches!(t.state, ThreadState::Waiting(..)))
            .map(|(&id, _)| id)
            .collect();
        for id in waiting {
            let Some(thread) = self.threads.get_mut(&id) else {
                continue;
            };
            let scope = Scope {
                instance: thread.instance,
                thread: id,
                this: thread.this,
            };
            let ThreadState::Waiting(expr, mut arm) =
                std::mem::replace(&mut thread.state, ThreadState::Scheduled)
            else {
                continue;
            };
            let fired = self.fire(&expr, &mut arm, input, scope, host);
            if fired {
                woken.push(id);
            } else if let Some(thread) = self.threads.get_mut(&id) {
                thread.state = ThreadState::Waiting(expr, arm);
            }
        }
        woken
    }

    /// Feed `input` to every armed handler (in arming order), starting a thread for each that
    /// fires.
    fn feed_handlers(&mut self, input: Input<'_>, host: &mut dyn MacroHost) {
        for i in 0..self.handlers.len() {
            if !self.handlers[i].active {
                continue;
            }
            let condition = self.handlers[i].condition.clone();
            let mut arm = std::mem::take(&mut self.handlers[i].arm);
            let scope = Scope {
                instance: self.handlers[i].instance,
                thread: self.handlers[i].owner,
                this: self.handlers[i].this,
            };
            let fired = self.fire(&condition, &mut arm, input, scope, host);
            let slot = &mut self.handlers[i];
            slot.arm = arm;
            if fired {
                if slot.repeat {
                    slot.arm.rearm(&condition, self.tick);
                } else {
                    slot.active = !slot.arm.is_spent(&condition);
                }
                let root = Root {
                    function: slot.function,
                    handler: Some(slot.handler),
                };
                let inner = slot.inner.clone();
                if self.threads.len() < MAX_THREADS {
                    let root = inner.as_ref().map_or(root, |i| i.root);
                    let id = self.spawn(scope.instance, root, scope.this);
                    if let Some(inner) = inner
                        && let Some(t) = self.threads.get_mut(&id)
                    {
                        // The blocks around the handler's code are done with before they begin.
                        t.frames[0].pc = usize::MAX;
                        t.frames.extend(inner.steps.iter().map(|&step| Frame {
                            step: Some(step),
                            pc: usize::MAX,
                            kind: FrameKind::Plain,
                        }));
                        if let Some(own) = t.frames.last_mut() {
                            own.pc = 0;
                        }
                    }
                } else {
                    self.count("Handler (thread limit)".to_string());
                }
            }
        }
    }

    /// Whether `expr` fires on `input` (module docs on the condition rules).
    fn fire(
        &mut self,
        expr: &BoolExpr,
        arm: &mut Arm,
        input: Input<'_>,
        scope: Scope,
        host: &mut dyn MacroHost,
    ) -> bool {
        match expr {
            BoolExpr::Event { kind, events } => {
                let Input::Event { name, object } = input else {
                    return false;
                };
                if arm.heard {
                    return false;
                }
                let mut any = false;
                for (i, (obj, event)) in events.iter().enumerate() {
                    if event != name {
                        continue;
                    }
                    let Some(o) = object else {
                        continue;
                    };
                    if self.eval(obj, scope, host).entities().contains(&o) {
                        any = true;
                        if let Some(s) = arm.seen.get_mut(i)
                            && !s.contains(&o)
                        {
                            s.push(o);
                        }
                    }
                }
                if *kind != EventKind::All || !any {
                    arm.heard = any;
                    return any;
                }
                // T09-027a: `event all(Group.Event)` waits for every member of the group, not for
                // the first one (`1_1_jungle`'s dropship fight lists its three spawners this way).
                //
                // T09-181, a deliberate departure: the original hears only what is raised after
                // the wait began, so `1_5_mdigbo_citysuburbs` is stuck for good when the player
                // crosses the last detector before the first Neanderthal of the final fight
                // dies. A `Wait` therefore does not wait for what can never come again.
                for (i, (obj, event)) in events.iter().enumerate() {
                    let members = self.eval(obj, scope, host).entities();
                    let mut over = Vec::new();
                    if arm.in_wait {
                        over.clone_from(&members);
                        over.retain(|&m| host.never_raises_again(m, event));
                    }
                    let done = arm.seen.get(i).is_some_and(|seen| {
                        !(seen.is_empty() && over.is_empty())
                            && members.iter().all(|m| seen.contains(m) || over.contains(m))
                    });
                    if !done {
                        return false;
                    }
                }
                arm.heard = true;
                true
            }
            BoolExpr::Time(e) => {
                if arm.heard || !matches!(input, Input::Tick) {
                    return false;
                }
                let secs = self.eval(e, scope, host).number().unwrap_or(0.0) as f32;
                arm.heard = self.tick >= due_tick_after(arm.start, secs, self.tick_hz);
                arm.heard
            }
            BoolExpr::Every(a) => {
                let fired = self.fire(a, &mut arm.children[0], input, scope, host);
                if fired {
                    arm.children[0].rearm(a, self.tick);
                }
                fired
            }
            BoolExpr::Counter { count, inner } => {
                if !self.fire(inner, &mut arm.children[0], input, scope, host) {
                    return false;
                }
                arm.children[0].rearm(inner, self.tick);
                arm.count += 1;
                arm.count == (*count).max(1)
            }
            BoolExpr::True => true,
            BoolExpr::False => false,
            BoolExpr::Or(a, b) => {
                self.fire(a, &mut arm.children[0], input, scope, host)
                    || self.fire(b, &mut arm.children[1], input, scope, host)
            }
            BoolExpr::And(a, b) => {
                self.fire(a, &mut arm.children[0], input, scope, host)
                    && self.fire(b, &mut arm.children[1], input, scope, host)
            }
            BoolExpr::AndThen(a, b) => {
                if !arm.phase {
                    if !self.fire(a, &mut arm.children[0], input, scope, host) {
                        return false;
                    }
                    arm.phase = true;
                    // The seconds of the second part begin now.
                    arm.children[1].rearm(b, self.tick);
                }
                let fired = self.fire(b, &mut arm.children[1], input, scope, host);
                if fired {
                    arm.children[0].rearm(a, self.tick);
                    arm.children[1].rearm(b, self.tick);
                }
                fired
            }
            BoolExpr::Not(a) => !self.fire(a, &mut arm.children[0], input, scope, host),
            BoolExpr::Compare { .. } | BoolExpr::Object(_) => self.level(expr, scope, host),
        }
    }

    /// A condition as a plain truth value (`If`, `for`): event and time conditions have no level
    /// and count as unsupported there.
    fn level(&mut self, expr: &BoolExpr, scope: Scope, host: &mut dyn MacroHost) -> bool {
        match expr {
            BoolExpr::True => true,
            BoolExpr::False => false,
            BoolExpr::Not(a) => !self.level(a, scope, host),
            BoolExpr::And(a, b) => self.level(a, scope, host) && self.level(b, scope, host),
            BoolExpr::Or(a, b) => self.level(a, scope, host) || self.level(b, scope, host),
            BoolExpr::Object(e) => self.eval(e, scope, host).truthy(),
            BoolExpr::Compare { op, left, right } => {
                let l = self.eval(left, scope, host);
                let r = self.eval(right, scope, host);
                compare(*op, &l, &r, &*host)
            }
            other => {
                self.count(format!("Condition {} as a value", kind_name(other)));
                false
            }
        }
    }

    fn variant(&mut self, v: &MacroVariant, scope: Scope) -> MacroValue {
        match v {
            MacroVariant::Str(s) => MacroValue::Str(s.clone()),
            MacroVariant::Var(name) => self.read(scope, name).cloned().unwrap_or_default(),
            MacroVariant::Int(i) => MacroValue::Int(*i),
            MacroVariant::Float(f) => MacroValue::Float(*f),
            MacroVariant::Bool(b) => MacroValue::Bool(*b),
            MacroVariant::This => MacroValue::Entity(scope.this),
            MacroVariant::Null => MacroValue::Null,
        }
    }

    fn eval(&mut self, e: &ObjExpr, scope: Scope, host: &mut dyn MacroHost) -> MacroValue {
        match e {
            ObjExpr::Var(name) => self.read(scope, name).cloned().unwrap_or_default(),
            ObjExpr::This => MacroValue::Entity(scope.this),
            ObjExpr::Null => MacroValue::Null,
            ObjExpr::Float(f) => MacroValue::Float(*f),
            ObjExpr::Int(i) => MacroValue::Int(*i),
            ObjExpr::Str(s) => MacroValue::Str(s.clone()),
            ObjExpr::Call { object, name, args } => {
                let target = match object {
                    Some(o) => self.eval(o, scope, host),
                    None => MacroValue::Null,
                };
                let args: Vec<MacroValue> = args.iter().map(|a| self.variant(a, scope)).collect();
                // T09-256: a call on a group (a variable that holds an array of handles, such as
                // `Simbas.GetLastSpawned()` of `1_7`) is refused by the original's call
                // evaluation ("called on non object value or non single object value"): it
                // answers an empty value and nothing is called on any member. (Actions are the
                // other way round: they run on every member.) The scripts that did this were
                // written against it: the Simbas of `1_7` chapter 15 keep the health they spawn
                // with.
                if matches!(target, MacroValue::Entities(_)) {
                    *self.group_calls.entry(name.clone()).or_insert(0) += 1;
                    return MacroValue::Null;
                }
                match host.call(&target, name, &args) {
                    Some(v) => v,
                    // T09-793: nothing is asked of an object that is gone.
                    None if target.entity().is_some_and(|e| host.is_gone(e)) => MacroValue::Null,
                    None => {
                        self.count(format!("Call {name}"));
                        MacroValue::Null
                    }
                }
            }
            ObjExpr::Assign { var, value } => {
                let v = self.eval(value, scope, host);
                self.assign(scope, var.clone(), v.clone());
                v
            }
            ObjExpr::Arith { op, left, right } => {
                let l = self.eval(left, scope, host);
                let r = self.eval(right, scope, host);
                arith(*op, &l, &r)
            }
            ObjExpr::Neg(a) => match self.eval(a, scope, host) {
                MacroValue::Int(i) => MacroValue::Int(i.wrapping_neg()),
                MacroValue::Float(f) => MacroValue::Float(-f),
                _ => MacroValue::Null,
            },
        }
    }

    /// Settle the current tick: let the host run its own due timers (collecting the latent slots
    /// they end), then run every thread due at or before the current tick, and repeat while
    /// either produced more work ([`MAX_SETTLE_ROUNDS`]) — a thread that starts a mover whose
    /// first think is due "now" (a 0.00001 s hop) is therefore served within the same tick.
    fn run_due(&mut self, host: &mut dyn MacroHost) {
        for _ in 0..MAX_SETTLE_ROUNDS {
            let mut progressed = false;
            for slot in host.advance(self.tick) {
                progressed = true;
                self.end_latent(slot);
            }
            while let Some(think) = self.queue.pop_due(self.tick) {
                progressed = true;
                self.run_thread(think.entity.index(), host);
            }
            if !progressed {
                return;
            }
        }
    }

    /// `CMacroLatentID::EndLatent` (T09-073): whoever holds the latent slot `slot` resumes (at
    /// the current tick, behind whatever is already due). Does nothing for a slot nobody holds.
    pub fn end_latent(&mut self, slot: EntityId) {
        if let Some(waiter) = self.latents.remove(&slot) {
            self.resume(waiter, slot);
        }
    }

    /// `CMacroLatentID::BeginLatent`: take `slot` for `waiter`, first ending its previous holder.
    fn begin_latent(&mut self, slot: EntityId, waiter: Waiter) {
        if let Some(previous) = self.latents.insert(slot, waiter) {
            self.resume(previous, slot);
        }
    }

    /// End the other slots a group's latent action began ([`MacroHost::superseded`]).
    fn end_superseded(&mut self, host: &mut dyn MacroHost) {
        for slot in host.superseded() {
            self.end_latent(slot);
        }
    }

    fn resume(&mut self, waiter: Waiter, slot: EntityId) {
        let Waiter::Thread(id) = waiter else {
            return;
        };
        if let Some(t) = self.threads.get_mut(&id)
            && matches!(t.state, ThreadState::Latent(s) if s == slot)
        {
            t.state = ThreadState::Scheduled;
            self.queue.set(key(id), self.tick, 0);
        }
    }

    /// How many latent slots are held right now (tests and diagnostics).
    #[must_use]
    pub fn latent_held(&self) -> usize {
        self.latents.len()
    }

    fn finish(&mut self, id: u32) {
        self.threads.remove(&id);
        self.queue.clear(key(id));
        // A repeating handler lives as long as the run of its function: the flower's
        // `FlowerHealthControl` of `2_6_bossarena` must not go on ending later recharges. So does
        // any handler of a function whose body waits (T09-315): the original polls a function's
        // handlers only while the function's own thread runs, which is why the level scripts park
        // a thread on `Wait (False)` to keep theirs, and `1_2`'s Fight_02 handlers must not start
        // the Simba plane's camera after the chapter ended. **Stand-in:** a function whose body
        // never waits keeps its handlers (5 such functions in 2_3 and 5_3 lean on a sync action
        // that may not block here).
        self.handlers
            .retain(|h| !(h.owner == id && (h.repeat || h.ends_with_thread)));
        self.latents.retain(|_, w| *w != Waiter::Thread(id));
        let joiners: Vec<u32> = self
            .threads
            .iter()
            .filter(|(_, t)| matches!(t.state, ThreadState::Joined(c) if c == id))
            .map(|(&j, _)| j)
            .collect();
        for j in joiners {
            if let Some(t) = self.threads.get_mut(&j) {
                t.state = ThreadState::Scheduled;
            }
            self.queue.set(key(j), self.tick, 0);
        }
    }

    /// A line of the log (module docs): what the thread of `scope` did, and to whom.
    fn note(
        &self,
        scope: Scope,
        root: Root,
        what: std::fmt::Arguments<'_>,
        target: Option<&MacroValue>,
        host: &dyn MacroHost,
    ) {
        let Some(instance) = self.instances.get(scope.instance) else {
            return;
        };
        let function = instance.program.functions.get(root.function);
        let targets: Vec<String> = target
            .map(MacroValue::entities)
            .unwrap_or_default()
            .into_iter()
            .map(|t| host.name_of(t))
            .collect();
        tracing::debug!(
            tick = self.tick,
            thread = scope.thread,
            this = %host.name_of(scope.this),
            targets = %targets.join(", "),
            "script {}.{}{}: {what}",
            host.name_of(instance.entity),
            function.map_or("?", |f| f.name.as_str()),
            root.handler.map_or(String::new(), |h| format!(" handler {h}")),
        );
    }

    /// Run thread `id` until it blocks, finishes or uses up [`MAX_STEPS_PER_RUN`].
    #[allow(clippy::too_many_lines)]
    fn run_thread(&mut self, id: u32, host: &mut dyn MacroHost) {
        let Some(thread) = self.threads.get_mut(&id) else {
            return;
        };
        thread.state = ThreadState::Scheduled;
        let scope = Scope {
            instance: thread.instance,
            thread: id,
            this: thread.this,
        };
        let instance = scope.instance;
        let root = thread.root;
        let fresh = matches!(thread.frames.as_slice(), [f] if f.pc == 0);
        let followed = tracing::enabled!(tracing::Level::DEBUG);
        if followed && fresh {
            self.note(scope, root, format_args!("starts"), None, host);
        }
        let program = Arc::clone(&self.instances[instance].program);
        for _ in 0..MAX_STEPS_PER_RUN {
            let Some(thread) = self.threads.get_mut(&id) else {
                return;
            };
            let steps: Vec<Step> = thread.frames.iter().filter_map(|f| f.step).collect();
            let Some(block) = resolve(&program, root, &steps) else {
                self.finish(id);
                return;
            };
            let Some(frame) = thread.frames.last_mut() else {
                self.finish(id);
                return;
            };
            if frame.pc >= block.statements.len() {
                self.end_of_block(id, &program, root, host);
                continue;
            }
            let index = frame.pc;
            frame.pc += 1;
            let statement = &block.statements[index];
            self.executed += 1;
            match statement {
                MacroStatement::Action {
                    object,
                    name,
                    args,
                    is_async,
                } => {
                    let target = self.eval(object, scope, host);
                    let args: Vec<MacroValue> =
                        args.iter().map(|a| self.variant(a, scope)).collect();
                    if name == "StartFunction"
                        && let Some(child) = self.start_function_action(&target, &args)
                    {
                        if followed {
                            let how = if *is_async { "async " } else { "" };
                            let what = format_args!("{how}{name}{args:?} -> thread {child}");
                            self.note(scope, root, what, Some(&target), host);
                        }
                        // T09-862: the action lasts as long as the function it started.
                        if *is_async {
                            continue;
                        }
                        if let Some(t) = self.threads.get_mut(&id) {
                            t.state = ThreadState::Joined(child);
                        }
                        return;
                    }
                    // T09-793: the original warns of an action on an empty variable and goes on;
                    // an empty group is not worth a warning.
                    if target.is_no_object() {
                        self.count(format!("Action {name} (empty variable)"));
                        continue;
                    }
                    let outcome = host.action(&target, name, &args);
                    if followed {
                        let how = if *is_async { "async " } else { "" };
                        let what = format_args!("{how}{name}{args:?} -> {outcome:?}");
                        self.note(scope, root, what, Some(&target), host);
                    }
                    match outcome {
                        ActionOutcome::Done => {}
                        ActionOutcome::Unsupported => self.count(format!("Action {name}")),
                        ActionOutcome::Yield if !*is_async => {
                            // Yield_t: due one tick ahead, so never this step.
                            self.queue.set(key(id), self.tick + 1, 0);
                            return;
                        }
                        ActionOutcome::Yield => {}
                        ActionOutcome::Latent(slot) if *is_async => {
                            self.end_superseded(host);
                            self.begin_latent(slot, Waiter::Async);
                        }
                        ActionOutcome::Latent(slot) => {
                            self.end_superseded(host);
                            self.begin_latent(slot, Waiter::Thread(id));
                            if let Some(t) = self.threads.get_mut(&id) {
                                t.state = ThreadState::Latent(slot);
                            }
                            return;
                        }
                    }
                }
                MacroStatement::Wait(cond) => match cond {
                    BoolExpr::True => {}
                    BoolExpr::Time(e) => {
                        let secs = self.eval(e, scope, host).number().unwrap_or(0.0) as f32;
                        // A wait always yields: a loop of `Wait 0` (the length of an animation
                        // of a dead puppet) must not hang the game.
                        let due = due_tick_after(self.tick, secs, self.tick_hz);
                        self.queue.set(key(id), due.max(self.tick + 1), 0);
                        return;
                    }
                    BoolExpr::False => {
                        if let Some(t) = self.threads.get_mut(&id) {
                            t.state = ThreadState::Parked;
                        }
                        return;
                    }
                    other => {
                        let mut arm = Arm::new(other, self.tick);
                        arm.in_wait = true;
                        if let Some(t) = self.threads.get_mut(&id) {
                            t.state = ThreadState::Waiting(other.clone(), arm);
                        }
                        return;
                    }
                },
                MacroStatement::Assign { var, value } => {
                    let v = self.eval(value, scope, host);
                    self.assign(scope, var.clone(), v);
                }
                MacroStatement::SendEvent { object, event } => {
                    let target = self.eval(object, scope, host);
                    self.send_event(target.entity(), event, host);
                }
                MacroStatement::If { clauses, otherwise } => {
                    let mut chosen = None;
                    for (k, (c, _)) in clauses.iter().enumerate() {
                        if self.level(c, scope, host) {
                            chosen = Some(k);
                            break;
                        }
                    }
                    let which = chosen.or(otherwise.as_ref().map(|_| ELSE));
                    if let Some(which) = which {
                        self.push(id, (index, which), FrameKind::Plain);
                    }
                }
                // `global var Type Name` makes `Name` the instance's own, void, each time it runs;
                // a plain `var` only hints the editor.
                MacroStatement::VarHint {
                    name, global: true, ..
                } => {
                    self.instances[instance]
                        .vars
                        .insert(name.clone(), MacroValue::Null);
                }
                MacroStatement::VarHint { .. } | MacroStatement::Error => {}
                MacroStatement::Print { .. } => {}
                MacroStatement::Run {
                    object,
                    function,
                    is_async,
                } => {
                    let target = self.eval(object, scope, host);
                    // One more thread of this instance, running this program's function with
                    // `This` = the object, whatever it is (module docs). A group starts one
                    // thread per member (the original's run statement does, unlike its calls); a
                    // `Run` that waits waits for the last of them. A value that is neither an
                    // object nor a group, or a function the program does not have, runs nothing
                    // and the statement is over.
                    let child = target
                        .entities()
                        .into_iter()
                        .filter_map(|this| self.start_function(instance, function, this))
                        .last();
                    match child {
                        Some(child) if !*is_async => {
                            if let Some(t) = self.threads.get_mut(&id) {
                                t.state = ThreadState::Joined(child);
                            }
                            return;
                        }
                        Some(_) => {}
                        None => self.count(format!(
                            "{} {function} ({})",
                            if *is_async { "RunAsync" } else { "Run" },
                            if target.is_no_object() {
                                "empty variable"
                            } else {
                                "no such macro function"
                            }
                        )),
                    }
                }
                MacroStatement::Foreach {
                    var, collection, ..
                } => {
                    let items = self
                        .read(scope, collection)
                        .map(MacroValue::entities)
                        .unwrap_or_default();
                    if let Some((at, member)) = next_member(&items, 0, host) {
                        self.assign_loop(scope, var.clone(), MacroValue::Entity(member));
                        self.push(
                            id,
                            (index, 0),
                            FrameKind::Foreach {
                                var: var.clone(),
                                items,
                                next: at + 1,
                            },
                        );
                    }
                }
                MacroStatement::For {
                    init, condition, ..
                } => {
                    self.eval(init, scope, host);
                    if self.level(condition, scope, host) {
                        self.push(id, (index, 0), FrameKind::For);
                    }
                }
                MacroStatement::Break => {
                    let Some(t) = self.threads.get_mut(&id) else {
                        return;
                    };
                    let mut handled = false;
                    while let Some(f) = t.frames.pop() {
                        handled |= matches!(f.kind, FrameKind::Handled);
                        if matches!(f.kind, FrameKind::Foreach { .. } | FrameKind::For) {
                            break;
                        }
                    }
                    let depth = t.frames.len();
                    if depth == 0 {
                        self.finish(id);
                        return;
                    }
                    if handled {
                        self.drop_inner_handlers(id, depth);
                    }
                }
                MacroStatement::ExitThread => {
                    self.finish(id);
                    return;
                }
                MacroStatement::ExitAllThreads => {
                    let mine: Vec<u32> = self
                        .threads
                        .iter()
                        .filter(|(_, t)| t.instance == instance)
                        .map(|(&t, _)| t)
                        .collect();
                    for t in mine {
                        self.finish(t);
                    }
                    return;
                }
                MacroStatement::Block(_) => self.push(id, (index, 0), FrameKind::Plain),
                MacroStatement::HandledBlock { handlers, .. } => {
                    self.push(id, (index, 0), FrameKind::Handled);
                    let depth = steps.len() + 2;
                    for (h, handler) in handlers.iter().enumerate() {
                        let mut to = steps.clone();
                        to.push((index, h + 1));
                        let inner = InnerHandler {
                            root,
                            steps: to,
                            depth,
                        };
                        self.arm_handler(scope, handler, (root.function, h), true, Some(inner));
                    }
                }
            }
        }
        // Out of steps: resume next tick (a loop without a Wait must not hang the game).
        self.count("Loop without a wait (yielded)".to_string());
        self.queue.set(key(id), self.tick + 1, 0);
    }

    fn push(&mut self, id: u32, step: Step, kind: FrameKind) {
        if let Some(t) = self.threads.get_mut(&id) {
            t.frames.push(Frame {
                step: Some(step),
                pc: 0,
                kind,
            });
        }
    }

    /// The current frame ran off its block's end: loop again or pop it.
    fn end_of_block(
        &mut self,
        id: u32,
        program: &MacroProgram,
        root: Root,
        host: &mut dyn MacroHost,
    ) {
        let Some(thread) = self.threads.get_mut(&id) else {
            return;
        };
        let scope = Scope {
            instance: thread.instance,
            thread: id,
            this: thread.this,
        };
        let Some(frame) = thread.frames.last_mut() else {
            return;
        };
        match &mut frame.kind {
            FrameKind::Plain | FrameKind::Handled => {}
            FrameKind::Foreach { var, items, next } => {
                if let Some((at, item)) = next_member(items, *next, host) {
                    *next = at + 1;
                    frame.pc = 0;
                    let var = var.clone();
                    self.assign_loop(scope, var, MacroValue::Entity(item));
                    return;
                }
            }
            FrameKind::For => {
                // Re-read the `for` statement from the parent block.
                let steps: Vec<Step> = thread.frames.iter().filter_map(|f| f.step).collect();
                let (parent_steps, last) = steps.split_at(steps.len().saturating_sub(1));
                let stmt = resolve(program, root, parent_steps)
                    .zip(last.first())
                    .and_then(|(b, &(i, _))| b.statements.get(i));
                if let Some(MacroStatement::For {
                    condition, step, ..
                }) = stmt
                {
                    let (condition, step) = (condition.clone(), step.clone());
                    self.eval(&step, scope, host);
                    if self.level(&condition, scope, host) {
                        if let Some(f) = self.threads.get_mut(&id).and_then(|t| t.frames.last_mut())
                        {
                            f.pc = 0;
                        }
                        return;
                    }
                }
            }
        }
        let Some(thread) = self.threads.get_mut(&id) else {
            return;
        };
        let left = thread.frames.pop();
        let depth = thread.frames.len();
        if depth == 0 {
            self.finish(id);
        } else if left.is_some_and(|f| matches!(f.kind, FrameKind::Handled)) {
            self.drop_inner_handlers(id, depth);
        }
    }
}

fn compare(op: CompareOp, l: &MacroValue, r: &MacroValue, host: &dyn MacroHost) -> bool {
    if let (Some(a), Some(b)) = (l.number(), r.number()) {
        return match op {
            CompareOp::Eq => a == b,
            CompareOp::Ne => a != b,
            CompareOp::Lt => a < b,
            CompareOp::Le => a <= b,
            CompareOp::Gt => a > b,
            CompareOp::Ge => a >= b,
        };
    }
    // Entities, strings and NULL: only equality is meaningful.
    // A null entity handle equals NULL, and so does the handle of an entity that is gone.
    let null_like = |v: &MacroValue| match v {
        MacroValue::Null => true,
        MacroValue::Entity(e) => e.is_null() || host.is_gone(*e),
        _ => false,
    };
    let equal = l == r || (null_like(l) && null_like(r));
    match op {
        CompareOp::Eq => equal,
        CompareOp::Ne => !equal,
        _ => false,
    }
}

fn arith(op: ArithOp, l: &MacroValue, r: &MacroValue) -> MacroValue {
    match (l, r) {
        // T09-020g: vectors add and subtract part by part and scale by a number.
        (MacroValue::Position(a), MacroValue::Position(b)) => match op {
            ArithOp::Add => MacroValue::Position([a[0] + b[0], a[1] + b[1], a[2] + b[2]]),
            ArithOp::Sub => MacroValue::Position([a[0] - b[0], a[1] - b[1], a[2] - b[2]]),
            _ => MacroValue::Null,
        },
        (MacroValue::Position(v), n) | (n, MacroValue::Position(v))
            if op == ArithOp::Mul && n.number().is_some() =>
        {
            let k = n.number().unwrap_or(0.0) as f32;
            MacroValue::Position(v.map(|x| x * k))
        }
        (MacroValue::Int(a), MacroValue::Int(b)) => match op {
            ArithOp::Add => MacroValue::Int(a.wrapping_add(*b)),
            ArithOp::Sub => MacroValue::Int(a.wrapping_sub(*b)),
            ArithOp::Mul => MacroValue::Int(a.wrapping_mul(*b)),
            ArithOp::Div => a.checked_div(*b).map_or(MacroValue::Null, MacroValue::Int),
        },
        _ => match (l.number(), r.number()) {
            (Some(a), Some(b)) => MacroValue::Float(match op {
                ArithOp::Add => a + b,
                ArithOp::Sub => a - b,
                ArithOp::Mul => a * b,
                ArithOp::Div => {
                    if b == 0.0 {
                        return MacroValue::Null;
                    }
                    a / b
                }
            }),
            _ => MacroValue::Null,
        },
    }
}

/// What loading one level's macro entities found (`crate::entities::GameplayWorld::load_macros`).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct MacroLoadReport {
    /// `CMacroEntity` placements read.
    pub entities: usize,
    /// Embedded programs that parsed fully.
    pub programs_parsed: usize,
    /// Embedded programs that did not parse (their entities stay inert).
    pub programs_failed: usize,
    /// Entities whose program is an external `.mac` file not provided yet.
    pub files_pending: usize,
    /// `.mac` files provided and parsed.
    pub files_loaded: usize,
    /// `.mac` files that could not be read or parsed.
    pub files_failed: usize,
    /// Why the world's macro graph could not be read at all, if it could not.
    pub error: Option<String>,
}

#[cfg(test)]
#[path = "macros_tests.rs"]
mod tests;
