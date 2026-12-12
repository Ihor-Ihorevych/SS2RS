//! The level-script (macro) interpreter, minimal slice (roadmap T09-070).
//!
//! Specs: `docs/re/wld-macro.md` (the tree, the binding rules, the help text's "a handler runs as
//! a new thread whenever its condition fires"), `docs/re/main-loop.md` sections 5.1 and 7 with
//! test vectors 25-28 (when a macro runs at all), `docs/re/trigger-area-rules.md` (the detector
//! commands this slice actually performs). The tree comes from [`ss2_sim::wld_macro`].
//!
//! ## Design
//!
//! * **Instances.** One [`MacroRuntime`] instance per `CMacroEntity`: its program, the function it
//!   runs, its variables (the entity's bindings, then whatever the script assigns) and `This`.
//! * **Boot once.** [`MacroRuntime::boot`] starts every instance's function exactly once, in the
//!   order the instances were added (the world's entity order), and runs each thread until it
//!   blocks (`main-loop.md` 5.1, vector 25: `CExecuteMacrosIterator` from
//!   `ResetWorldToChapter_internal`). Nothing ever sweeps the instances per frame afterwards.
//! * **Threads and the think queue.** Every thread is resumed only through one
//!   [`ss2_sim::ThinkQueue`] (the engine-generic think queue, `main-loop.md` 7), keyed by a
//!   per-thread id: `Wait N sec` is `Sleep_t` (due = now + round(N × tick rate), vector 26), a
//!   latent action that has to suspend is `Yield_t` (due = now + 1 tick: never this step, always
//!   the next, vector 27), and anything that wakes a thread (a matching event, a condition, a
//!   finished `Run`) schedules it at the current tick. Ties run in scheduling order (FIFO,
//!   vector 28) because that is the queue's own rule. A non-`Async` `Action` runs inline
//!   (`EnterLatent_t`): it creates no queue entry unless the host says it must suspend.
//! * **Conditions** (`On (…)` handlers and condition `Wait`s) are small state machines fed two
//!   kinds of input: a delivered named event (`GameEvent::Named` from `crate::triggers`, matched
//!   by event name and by the object the event is on) and a per-tick poll. `every (c)` makes a
//!   handler repeat until the run of its function ends; a handler without it fires once (help text, **low** confidence:
//!   `wld-macro.md` lists the handler semantics as open). `n times (c)` fires on the n-th firing
//!   of `c`, `(a) and then (b)` on `b` after `a`, `event all(…)` once every listed event has been
//!   seen; comparisons and `True` are level conditions, true on whatever input sees them true.
//! * **The host** ([`MacroHost`]) performs everything outside the interpreter: actions on world
//!   objects, `Send event`, calls. It answers [`ActionOutcome::Unsupported`]/`None` for what it
//!   does not know, and the interpreter **counts** that by kind ([`MacroRuntime::unsupported`])
//!   and carries on (an unsupported action finishes at once; an unsupported call yields `NULL`;
//!   an unsupported condition never fires) instead of failing.
//!
//! * **A call on a group** (a variable that holds an array of handles: `Simbas.GetLastSpawned()`)
//!   is answered with nothing and never reaches the host ([`MacroRuntime::group_calls`] counts
//!   it): the original's call evaluation refuses anything but one object. An action on a group
//!   is the other way round (every member gets it, [`MacroValue::entities`]).
//!
//! Sim-safe: ordered maps only, no clock of its own (the caller passes `dt` and a fixed tick rate),
//! so the same calls always give the same host calls in the same order.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_sim::wld_macro::{
    ArithOp, BoolExpr, CompareOp, EventKind, MacroBlock, MacroProgram, MacroStatement,
    MacroVariant, ObjExpr,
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

/// A value as a script sees it.
#[derive(Clone, Debug, PartialEq, Default)]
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
}

/// Where a thread's code starts: a function body or one of its handlers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Root {
    function: usize,
    handler: Option<usize>,
}

/// How to get from a block to one of its statement's nested blocks: the statement index and which
/// nested block (an `If` clause index, [`ELSE`] for the bare else, `0` for loop/plain bodies).
type Step = (usize, usize);
const ELSE: usize = usize::MAX;

#[derive(Clone, Debug)]
enum FrameKind {
    Plain,
    Foreach {
        var: String,
        items: Vec<EntityId>,
        next: usize,
    },
    For,
}

#[derive(Clone, Debug)]
struct Frame {
    step: Option<Step>,
    pc: usize,
    kind: FrameKind,
}

#[derive(Clone, Debug)]
enum ThreadState {
    /// In the think queue (or running).
    Scheduled,
    /// Waiting for a condition.
    Waiting(BoolExpr, Arm),
    /// Waiting for a `Run` child to finish.
    Joined(u32),
    /// Suspended on a host latent slot ([`ActionOutcome::Latent`]).
    Latent(EntityId),
    /// `Wait (False)` or an unsupported wait: never resumes.
    Parked,
}

#[derive(Clone, Debug)]
struct Thread {
    instance: usize,
    root: Root,
    frames: Vec<Frame>,
    state: ThreadState,
}

/// The state of one condition node (mirrors the [`BoolExpr`] tree).
#[derive(Clone, Debug, Default)]
struct Arm {
    start: u64,
    count: i64,
    phase: bool,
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
            seen,
            children,
            in_wait: false,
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

#[derive(Clone, Debug)]
struct HandlerSlot {
    instance: usize,
    function: usize,
    handler: usize,
    /// The thread of the function run that armed it.
    owner: u32,
    /// The condition with a top-level `every` stripped.
    condition: BoolExpr,
    repeat: bool,
    arm: Arm,
    active: bool,
}

#[derive(Clone, Debug)]
struct Instance {
    entity: EntityId,
    program: Arc<MacroProgram>,
    function: String,
    vars: BTreeMap<String, MacroValue>,
    /// Whether the boot starts [`Self::function`] (`CMacroEntity.4`); an instance without it
    /// waits for a script's `StartFunction`.
    auto_start: bool,
    /// An instance made at run time to run one of another instance's functions with `This` set
    /// to an entity that is not a macro entity ([`MacroRuntime::instance_on`]), not a level's
    /// own macro entity.
    borrowed: bool,
    /// The variables its own statements have assigned: a borrowed instance takes every other
    /// one from the instance that calls on it ([`MacroRuntime::instance_on`]).
    own: BTreeSet<String>,
    /// The instance that last ran one of its functions on a borrowed instance: the variables of
    /// that caller are the ones the run reads and assigns ([`MacroRuntime::home`]).
    origin: Option<usize>,
}

/// The macro interpreter of one level (module docs).
#[derive(Debug, Clone)]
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
}

/// Who waits on a latent slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
            borrowed: false,
            own: BTreeSet::new(),
            origin: None,
        });
    }

    /// The level macro entity whose `This` is `entity`, if there is one.
    fn instance_of(&self, entity: EntityId) -> Option<usize> {
        self.instances
            .iter()
            .position(|i| i.entity == entity && !i.borrowed)
    }

    /// An instance that runs `source`'s program with `This` = `entity` (`Run Spawnee.Behaviour`
    /// on a puppet, `StartFunction("Main", Spawnee)`): the functions of a program are written
    /// for an object of their class (`Macro Name Class`), and the object they run on need not be
    /// a macro entity. Made once per (entity, program) and reused. At every call it takes
    /// `source`'s variables as they are then, but for the ones it assigns itself: the flower
    /// `2_6_bossarena` runs `FlowerHealthControl` on reads which flower the caller chose, and
    /// each flower counts its own health.
    fn instance_on(&mut self, source: usize, entity: EntityId) -> usize {
        let program = Arc::clone(&self.instances[source].program);
        if let Some(i) = self
            .instances
            .iter()
            .position(|i| i.borrowed && i.entity == entity && Arc::ptr_eq(&i.program, &program))
        {
            if i != source {
                let theirs: Vec<_> = self.instances[source]
                    .vars
                    .iter()
                    .filter(|(name, _)| !self.instances[i].own.contains(*name))
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect();
                self.instances[i].vars.extend(theirs);
                self.instances[i].origin = Some(source);
            }
            return i;
        }
        let mut copy = self.instances[source].clone();
        copy.entity = entity;
        copy.auto_start = false;
        copy.borrowed = true;
        copy.own = BTreeSet::new();
        copy.origin = Some(source);
        self.instances.push(copy);
        self.instances.len() - 1
    }

    /// The instance whose variable `name` a run in `instance` reads and assigns. A function run
    /// on another object shares the variables its caller has: `4_4_bossarena`'s `Recharge`, run on
    /// the boss, clears the chapter's `RequiresRecharging`, and its `HandClosing` sees the
    /// chapter's `ClosingInterupted` set while it waits (without that the boss flies back to his
    /// diamond every second). A name the caller does not have stays the run's own: each flower of
    /// `2_6_bossarena` counts its own `Health` ([`Self::instance_on`]).
    fn home(&self, mut instance: usize, name: &str) -> usize {
        for _ in 0..8 {
            let here = &self.instances[instance];
            match here.origin {
                Some(origin)
                    if here.borrowed
                        && origin != instance
                        && !here.own.contains(name)
                        && self.instances[origin].vars.contains_key(name) =>
                {
                    instance = origin;
                }
                _ => break,
            }
        }
        instance
    }

    /// The value of variable `name` as a run in `instance` sees it ([`Self::home`]).
    fn read(&self, instance: usize, name: &str) -> Option<&MacroValue> {
        self.instances[self.home(instance, name)].vars.get(name)
    }

    fn assign(&mut self, instance: usize, var: String, value: MacroValue) {
        let home = self.home(instance, &var);
        let target = &mut self.instances[home];
        if home == instance {
            target.own.insert(var.clone());
        }
        target.vars.insert(var, value);
    }

    /// A `foreach` variable: always the run's own, so two loops over the same name in a caller
    /// and in a function it runs on another object do not step on each other.
    fn assign_own(&mut self, instance: usize, var: String, value: MacroValue) {
        let target = &mut self.instances[instance];
        target.own.insert(var.clone());
        target.vars.insert(var, value);
    }

    /// How many instances were added.
    #[must_use]
    pub fn instance_count(&self) -> usize {
        self.instances.len()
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
        let waits = self.threads.values().filter_map(|t| match &t.state {
            ThreadState::Waiting(expr, _) => Some((t.instance, expr)),
            _ => None,
        });
        let handlers = self
            .handlers
            .iter()
            .filter(|h| h.active)
            .map(|h| (h.instance, &h.condition));
        let mut out = Vec::new();
        for (instance, expr) in waits.chain(handlers) {
            awaited(expr, &self.instances[instance], &mut out);
        }
        out.sort();
        out.dedup();
        out
    }

    /// A variable of instance `index` (tests and diagnostics).
    #[must_use]
    pub fn variable(&self, index: usize, name: &str) -> Option<&MacroValue> {
        self.instances.get(index)?.vars.get(name)
    }

    fn count(&mut self, what: String) {
        *self.unsupported.entry(what).or_insert(0) += 1;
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
            if self.start_function(i, &name).is_none() {
                self.count(format!("Function {name} (not in the program)"));
            }
        }
        self.run_due(host);
    }

    /// `Action Macro.StartFunction("Name"[, Object])` on macro entities: each target starts its
    /// program's function `Name` as a new thread, with `This` = `Object` when one is given (the
    /// standard-behaviour macros of the retail levels are started this way for each spawnee).
    /// `false` when a target is not a macro entity or the name is missing, so the caller counts
    /// the action as unsupported.
    fn start_function_action(&mut self, target: &MacroValue, args: &[MacroValue]) -> bool {
        let Some(function) = args
            .first()
            .and_then(MacroValue::as_str)
            .map(str::to_string)
        else {
            return false;
        };
        let Some(targets) = target
            .entities()
            .into_iter()
            .map(|e| self.instance_of(e))
            .collect::<Option<Vec<usize>>>()
        else {
            return false;
        };
        if targets.is_empty() {
            return false;
        }
        let this = args.get(1).and_then(MacroValue::entity);
        let mut started = false;
        for t in targets {
            let t = match this {
                Some(e) if e != self.instances[t].entity => self.instance_on(t, e),
                _ => t,
            };
            started |= self.start_function(t, &function).is_some();
        }
        started
    }

    /// Start `function` of instance `index` as a new thread (arming its handlers); `None` if the
    /// program has no such function or the thread limit is reached.
    fn start_function(&mut self, index: usize, function: &str) -> Option<u32> {
        let program = Arc::clone(&self.instances.get(index)?.program);
        let f = program.functions.iter().position(|f| f.name == function)?;
        if self.threads.len() >= MAX_THREADS {
            self.count("Run (thread limit)".to_string());
            return None;
        }
        let owner = self.next_thread;
        for (h, handler) in program.functions[f].handlers.iter().enumerate() {
            let (condition, repeat) = match &handler.condition {
                BoolExpr::Every(inner) => ((**inner).clone(), true),
                other => (other.clone(), false),
            };
            let arm = Arm::new(&condition, self.tick);
            self.handlers.push(HandlerSlot {
                instance: index,
                function: f,
                handler: h,
                owner,
                condition,
                repeat,
                arm,
                active: true,
            });
        }
        Some(self.spawn(
            index,
            Root {
                function: f,
                handler: None,
            },
        ))
    }

    fn spawn(&mut self, instance: usize, root: Root) -> u32 {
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
    /// handler and waiting condition, then run whatever it woke.
    pub fn deliver_event(
        &mut self,
        name: &str,
        object: Option<EntityId>,
        host: &mut dyn MacroHost,
    ) {
        self.feed(Input::Event { name, object }, host);
        self.run_due(host);
    }

    fn feed(&mut self, input: Input<'_>, host: &mut dyn MacroHost) {
        // Waiting threads first (in thread order), then handlers (in arming order).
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
            let instance = thread.instance;
            let ThreadState::Waiting(expr, mut arm) =
                std::mem::replace(&mut thread.state, ThreadState::Scheduled)
            else {
                continue;
            };
            let fired = self.fire(&expr, &mut arm, input, instance, host);
            if fired {
                self.queue.set(key(id), self.tick, 0);
            } else if let Some(thread) = self.threads.get_mut(&id) {
                thread.state = ThreadState::Waiting(expr, arm);
            }
        }
        for i in 0..self.handlers.len() {
            if !self.handlers[i].active {
                continue;
            }
            let condition = self.handlers[i].condition.clone();
            let mut arm = std::mem::take(&mut self.handlers[i].arm);
            let instance = self.handlers[i].instance;
            let fired = self.fire(&condition, &mut arm, input, instance, host);
            let slot = &mut self.handlers[i];
            slot.arm = arm;
            if fired {
                if !slot.repeat {
                    slot.active = false;
                }
                let root = Root {
                    function: slot.function,
                    handler: Some(slot.handler),
                };
                if self.threads.len() < MAX_THREADS {
                    self.spawn(instance, root);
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
        instance: usize,
        host: &mut dyn MacroHost,
    ) -> bool {
        match expr {
            BoolExpr::Event { kind, events } => {
                let Input::Event { name, object } = input else {
                    return false;
                };
                let mut any = false;
                for (i, (obj, event)) in events.iter().enumerate() {
                    if event != name {
                        continue;
                    }
                    let Some(o) = object else {
                        continue;
                    };
                    if self.eval(obj, instance, host).entities().contains(&o) {
                        any = true;
                        if let Some(s) = arm.seen.get_mut(i)
                            && !s.contains(&o)
                        {
                            s.push(o);
                        }
                    }
                }
                if *kind != EventKind::All || !any {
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
                    let members = self.eval(obj, instance, host).entities();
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
                arm.seen.iter_mut().for_each(Vec::clear);
                true
            }
            BoolExpr::Time(e) => {
                if !matches!(input, Input::Tick) {
                    return false;
                }
                let secs = self.eval(e, instance, host).number().unwrap_or(0.0) as f32;
                let due = due_tick_after(arm.start, secs, self.tick_hz);
                if self.tick >= due {
                    arm.start = self.tick;
                    return true;
                }
                false
            }
            BoolExpr::Every(a) => self.fire(a, &mut arm.children[0], input, instance, host),
            BoolExpr::Counter { count, inner } => {
                if self.fire(inner, &mut arm.children[0], input, instance, host) {
                    arm.count += 1;
                    if arm.count >= (*count).max(1) {
                        arm.count = 0;
                        return true;
                    }
                }
                false
            }
            BoolExpr::True => true,
            BoolExpr::False => false,
            BoolExpr::Or(a, b) => {
                let (left, right) = arm.children.split_at_mut(1);
                let x = self.fire(a, &mut left[0], input, instance, host);
                let y = self.fire(b, &mut right[0], input, instance, host);
                x || y
            }
            BoolExpr::And(a, b) => {
                let (left, right) = arm.children.split_at_mut(1);
                let x = self.fire(a, &mut left[0], input, instance, host);
                let y = self.fire(b, &mut right[0], input, instance, host);
                x && y
            }
            BoolExpr::AndThen(a, b) => {
                let (left, right) = arm.children.split_at_mut(1);
                if arm.phase {
                    if self.fire(b, &mut right[0], input, instance, host) {
                        arm.phase = false;
                        return true;
                    }
                } else if self.fire(a, &mut left[0], input, instance, host) {
                    arm.phase = true;
                }
                false
            }
            BoolExpr::Not(a) => !self.fire(a, &mut arm.children[0], input, instance, host),
            BoolExpr::Compare { .. } | BoolExpr::Object(_) => self.level(expr, instance, host),
        }
    }

    /// A condition as a plain truth value (`If`, `for`): event and time conditions have no level
    /// and count as unsupported there.
    fn level(&mut self, expr: &BoolExpr, instance: usize, host: &mut dyn MacroHost) -> bool {
        match expr {
            BoolExpr::True => true,
            BoolExpr::False => false,
            BoolExpr::Not(a) => !self.level(a, instance, host),
            BoolExpr::And(a, b) => self.level(a, instance, host) && self.level(b, instance, host),
            BoolExpr::Or(a, b) => self.level(a, instance, host) || self.level(b, instance, host),
            BoolExpr::Object(e) => self.eval(e, instance, host).truthy(),
            BoolExpr::Compare { op, left, right } => {
                let l = self.eval(left, instance, host);
                let r = self.eval(right, instance, host);
                compare(*op, &l, &r, &*host)
            }
            other => {
                self.count(format!("Condition {} as a value", kind_name(other)));
                false
            }
        }
    }

    fn variant(&mut self, v: &MacroVariant, instance: usize) -> MacroValue {
        match v {
            MacroVariant::Str(s) => MacroValue::Str(s.clone()),
            MacroVariant::Var(name) => self.read(instance, name).cloned().unwrap_or_default(),
            MacroVariant::Int(i) => MacroValue::Int(*i),
            MacroVariant::Float(f) => MacroValue::Float(*f),
            MacroVariant::Bool(b) => MacroValue::Bool(*b),
            MacroVariant::This => MacroValue::Entity(self.instances[instance].entity),
            MacroVariant::Null => MacroValue::Null,
        }
    }

    fn eval(&mut self, e: &ObjExpr, instance: usize, host: &mut dyn MacroHost) -> MacroValue {
        match e {
            ObjExpr::Var(name) => self.read(instance, name).cloned().unwrap_or_default(),
            ObjExpr::This => MacroValue::Entity(self.instances[instance].entity),
            ObjExpr::Null => MacroValue::Null,
            ObjExpr::Float(f) => MacroValue::Float(*f),
            ObjExpr::Int(i) => MacroValue::Int(*i),
            ObjExpr::Str(s) => MacroValue::Str(s.clone()),
            ObjExpr::Call { object, name, args } => {
                let target = match object {
                    Some(o) => self.eval(o, instance, host),
                    None => MacroValue::Null,
                };
                let args: Vec<MacroValue> =
                    args.iter().map(|a| self.variant(a, instance)).collect();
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
                    None => {
                        self.count(format!("Call {name}"));
                        MacroValue::Null
                    }
                }
            }
            ObjExpr::Assign { var, value } => {
                let v = self.eval(value, instance, host);
                self.assign(instance, var.clone(), v.clone());
                v
            }
            ObjExpr::Arith { op, left, right } => {
                let l = self.eval(left, instance, host);
                let r = self.eval(right, instance, host);
                arith(*op, &l, &r)
            }
            ObjExpr::Neg(a) => match self.eval(a, instance, host) {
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
        // `FlowerHealthControl` of `2_6_bossarena` must not go on ending later recharges.
        self.handlers.retain(|h| !(h.repeat && h.owner == id));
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

    /// Run thread `id` until it blocks, finishes or uses up [`MAX_STEPS_PER_RUN`].
    #[allow(clippy::too_many_lines)]
    fn run_thread(&mut self, id: u32, host: &mut dyn MacroHost) {
        let Some(thread) = self.threads.get_mut(&id) else {
            return;
        };
        thread.state = ThreadState::Scheduled;
        let instance = thread.instance;
        let root = thread.root;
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
                    let target = self.eval(object, instance, host);
                    let args: Vec<MacroValue> =
                        args.iter().map(|a| self.variant(a, instance)).collect();
                    if name == "StartFunction" && self.start_function_action(&target, &args) {
                        continue;
                    }
                    match host.action(&target, name, &args) {
                        ActionOutcome::Done => {}
                        ActionOutcome::Unsupported => self.count(format!("Action {name}")),
                        ActionOutcome::Yield if !*is_async => {
                            // Yield_t: due one tick ahead, so never this step.
                            self.queue.set(key(id), self.tick + 1, 0);
                            return;
                        }
                        ActionOutcome::Yield => {}
                        ActionOutcome::Latent(slot) if *is_async => {
                            self.begin_latent(slot, Waiter::Async);
                        }
                        ActionOutcome::Latent(slot) => {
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
                        let secs = self.eval(e, instance, host).number().unwrap_or(0.0) as f32;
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
                    let v = self.eval(value, instance, host);
                    self.assign(instance, var.clone(), v);
                }
                MacroStatement::SendEvent { object, event } => {
                    let target = self.eval(object, instance, host);
                    host.send_event(target.entity(), event);
                }
                MacroStatement::If { clauses, otherwise } => {
                    let mut chosen = None;
                    for (k, (c, _)) in clauses.iter().enumerate() {
                        if self.level(c, instance, host) {
                            chosen = Some(k);
                            break;
                        }
                    }
                    let which = chosen.or(otherwise.as_ref().map(|_| ELSE));
                    if let Some(which) = which {
                        self.push(id, (index, which), FrameKind::Plain);
                    }
                }
                MacroStatement::VarHint { .. } | MacroStatement::Error => {}
                MacroStatement::Print { .. } => {}
                MacroStatement::Run {
                    object,
                    function,
                    is_async,
                } => {
                    let target = self.eval(object, instance, host);
                    // A macro entity runs its own program's function; any other object runs
                    // this program's function with itself as `This` (`instance_on`).
                    let target_instance = target.entity().map(|e| {
                        self.instance_of(e)
                            .unwrap_or_else(|| self.instance_on(instance, e))
                    });
                    let child = match target_instance {
                        Some(t) => self.start_function(t, function),
                        None => None,
                    };
                    match child {
                        Some(child) if !*is_async => {
                            if let Some(t) = self.threads.get_mut(&id) {
                                t.state = ThreadState::Joined(child);
                            }
                            return;
                        }
                        Some(_) => {}
                        None => self.count(format!(
                            "{} {function} (no such macro function)",
                            if *is_async { "RunAsync" } else { "Run" }
                        )),
                    }
                }
                MacroStatement::Foreach {
                    var, collection, ..
                } => {
                    let items = self
                        .read(instance, collection)
                        .map(MacroValue::entities)
                        .unwrap_or_default();
                    if let Some(&first) = items.first() {
                        self.assign_own(instance, var.clone(), MacroValue::Entity(first));
                        self.push(
                            id,
                            (index, 0),
                            FrameKind::Foreach {
                                var: var.clone(),
                                items,
                                next: 1,
                            },
                        );
                    }
                }
                MacroStatement::For {
                    init, condition, ..
                } => {
                    self.eval(init, instance, host);
                    if self.level(condition, instance, host) {
                        self.push(id, (index, 0), FrameKind::For);
                    }
                }
                MacroStatement::Break => {
                    let Some(t) = self.threads.get_mut(&id) else {
                        return;
                    };
                    while let Some(f) = t.frames.pop() {
                        if matches!(f.kind, FrameKind::Foreach { .. } | FrameKind::For) {
                            break;
                        }
                    }
                    if t.frames.is_empty() {
                        self.finish(id);
                        return;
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
        let instance = thread.instance;
        let Some(frame) = thread.frames.last_mut() else {
            return;
        };
        match &mut frame.kind {
            FrameKind::Plain => {}
            FrameKind::Foreach { var, items, next } => {
                if let Some(&item) = items.get(*next) {
                    *next += 1;
                    frame.pc = 0;
                    let var = var.clone();
                    self.assign_own(instance, var, MacroValue::Entity(item));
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
                    self.eval(&step, instance, host);
                    if self.level(&condition, instance, host) {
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
        thread.frames.pop();
        if thread.frames.is_empty() {
            self.finish(id);
        }
    }
}

/// Collect the events `expr` names into `out` ([`MacroRuntime::awaited_events`]).
fn awaited(expr: &BoolExpr, instance: &Instance, out: &mut Vec<(EntityId, String)>) {
    match expr {
        BoolExpr::Event { events, .. } => {
            for (object, name) in events {
                let objects = match object {
                    ObjExpr::This => vec![instance.entity],
                    ObjExpr::Var(v) => instance
                        .vars
                        .get(v)
                        .map(MacroValue::entities)
                        .unwrap_or_default(),
                    _ => Vec::new(),
                };
                out.extend(objects.into_iter().map(|o| (o, name.clone())));
            }
        }
        BoolExpr::Every(a) | BoolExpr::Not(a) | BoolExpr::Counter { inner: a, .. } => {
            awaited(a, instance, out);
        }
        BoolExpr::Or(a, b) | BoolExpr::And(a, b) | BoolExpr::AndThen(a, b) => {
            awaited(a, instance, out);
            awaited(b, instance, out);
        }
        _ => {}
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
#[derive(Clone, Debug, Default, PartialEq, Eq)]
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
