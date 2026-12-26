//! Whether every lift and every ride carries the player where it goes (roadmap T07-100). It looks at every mover of a
//! level whose clips scripts play and that a player can stand on, puts him there in a real game without a window, lets the
//! script start it (what the script waits for is reported to it when he cannot bring it about by standing there, and the
//! line says so), and follows him to the end of the way: standing still, walking about, jumping, at the edge, left behind;
//! through a save and its load in the middle of it, and through a death in the middle of it. Then a small flood from
//! where he ended says whether he can step off. It judges little: somebody reads it beside the level. How to start it:
//! `docs/SCENARIOS.md`. Needs the game data; what it prints is game content and stays out of the repository.

use super::*;
use ss2_game::macros::MacroValue;
use ss2_game::triggers::GameEvent;
use ss2_sim::wld_macro::{BoolExpr, MacroBlock, MacroStatement, MacroVariant, ObjExpr};

/// A clip that takes its rider less far than this is not a ride, metres.
const LEAST_WAY: f32 = 0.5;
/// Metres between two places tried on a platform.
const GRID: f32 = 0.5;
/// How far from his place on the platform he may end and still count as carried, metres.
const SLIPPED: f32 = 0.6;
/// The most places tried on one mover.
const MOST_STANDS: usize = 1500;

/// Something a script waits for before it plays a clip.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Gate {
    /// These events, all of them (the first of an "or").
    Events(Vec<(EntityId, String)>),
    Seconds(f32),
    /// Something the tool cannot bring about (a comparison, a count).
    Other,
}

/// One clip a script plays on a mover, and what comes before it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) struct Order {
    pub(in crate::app) mover: EntityId,
    command: String,
    pub(in crate::app) clip: Option<String>,
    script: EntityId,
    function: String,
    gates: Vec<Gate>,
}

type Vars = BTreeMap<String, MacroValue>;

fn entities_of(vars: &Vars, this: EntityId, object: &ObjExpr) -> Vec<EntityId> {
    match object {
        ObjExpr::Var(name) => vars.get(name).map(MacroValue::entities).unwrap_or_default(),
        ObjExpr::This => vec![this],
        _ => Vec::new(),
    }
}

/// The gates of a condition, in order.
fn gates_of(vars: &Vars, this: EntityId, c: &BoolExpr, out: &mut Vec<Gate>) {
    match c {
        BoolExpr::Event { kind, events } => {
            let mut all: Vec<(EntityId, String)> = Vec::new();
            for (object, name) in events {
                all.extend(
                    entities_of(vars, this, object)
                        .into_iter()
                        .map(|e| (e, name.clone())),
                );
            }
            if *kind != ss2_sim::wld_macro::EventKind::All {
                all.truncate(1);
            }
            out.push(Gate::Events(all));
        }
        BoolExpr::Time(ObjExpr::Float(s)) => out.push(Gate::Seconds(*s as f32)),
        BoolExpr::Time(ObjExpr::Int(s)) => out.push(Gate::Seconds(*s as f32)),
        BoolExpr::Every(a) | BoolExpr::Or(a, _) => gates_of(vars, this, a, out),
        BoolExpr::And(a, b) | BoolExpr::AndThen(a, b) => {
            gates_of(vars, this, a, out);
            gates_of(vars, this, b, out);
        }
        BoolExpr::Counter { count, inner } => {
            for _ in 0..*count {
                gates_of(vars, this, inner, out);
            }
        }
        BoolExpr::True => {}
        _ => out.push(Gate::Other),
    }
}

struct Walk<'a> {
    vars: &'a Vars,
    this: EntityId,
    function: &'a str,
    is_mover: &'a dyn Fn(EntityId) -> bool,
    out: Vec<Order>,
    /// The functions run from here, and after what.
    runs: Vec<(String, Vec<Gate>)>,
}

impl Walk<'_> {
    fn block(&mut self, block: &MacroBlock, gates: &mut Vec<Gate>) {
        for s in &block.statements {
            match s {
                MacroStatement::Wait(c) => gates_of(self.vars, self.this, c, gates),
                MacroStatement::Action {
                    object, name, args, ..
                } if matches!(
                    name.as_str(),
                    "PlayAnim" | "PlayAnimLoop" | "PlayAnimWait" | "PlayAnimStay" | "Start"
                ) =>
                {
                    let clip = args.first().and_then(|a| match a {
                        MacroVariant::Str(s) => Some(s.clone()),
                        MacroVariant::Var(v) => {
                            self.vars.get(v).and_then(|v| v.as_str().map(str::to_owned))
                        }
                        _ => None,
                    });
                    for mover in entities_of(self.vars, self.this, object) {
                        if (self.is_mover)(mover) {
                            self.out.push(Order {
                                mover,
                                command: name.clone(),
                                clip: clip.clone(),
                                script: self.this,
                                function: self.function.to_owned(),
                                gates: gates.clone(),
                            });
                        }
                    }
                }
                MacroStatement::Run { function, .. } => {
                    self.runs.push((function.clone(), gates.clone()));
                }
                MacroStatement::If { clauses, otherwise } => {
                    for (_, body) in clauses {
                        self.block(body, &mut gates.clone());
                    }
                    if let Some(body) = otherwise {
                        self.block(body, &mut gates.clone());
                    }
                }
                MacroStatement::Foreach { body, .. } | MacroStatement::For { body, .. } => {
                    self.block(body, &mut gates.clone());
                }
                MacroStatement::Block(body) => self.block(body, gates),
                MacroStatement::HandledBlock { body, handlers } => {
                    for h in handlers {
                        let mut g = gates.clone();
                        gates_of(self.vars, self.this, &h.condition, &mut g);
                        self.block(&h.body, &mut g);
                    }
                    self.block(body, gates);
                }
                _ => {}
            }
        }
    }
}

/// Every clip the level's scripts play on a mover.
pub(in crate::app) fn orders(g: &GameplayWorld) -> Vec<Order> {
    let movers: BTreeSet<EntityId> = g.movers().map(|(id, _)| id).collect();
    orders_of(g, &movers)
}

/// Every clip the level's scripts play on one of `movers`.
fn orders_of(g: &GameplayWorld, movers: &BTreeSet<EntityId>) -> Vec<Order> {
    let is_mover = |id: EntityId| movers.contains(&id);
    let mut out: Vec<Order> = Vec::new();
    for (this, _, vars, program) in g.macros().programs() {
        let mut found: Vec<Order> = Vec::new();
        let mut runs: Vec<(String, Vec<Gate>)> = Vec::new();
        for f in &program.functions {
            let mut walk = Walk {
                vars,
                this,
                function: &f.name,
                is_mover: &is_mover,
                out: Vec::new(),
                runs: Vec::new(),
            };
            walk.block(&f.body, &mut Vec::new());
            for h in &f.handlers {
                let mut gates = Vec::new();
                gates_of(vars, this, &h.condition, &mut gates);
                walk.block(&h.body, &mut gates);
            }
            found.append(&mut walk.out);
            runs.append(&mut walk.runs);
        }
        // A function another one runs comes after what that one waited for.
        for order in &mut found {
            if let Some((_, before)) = runs.iter().find(|(f, _)| *f == order.function) {
                let mut gates = before.clone();
                gates.append(&mut order.gates);
                order.gates = gates;
            }
        }
        out.append(&mut found);
    }
    out
}

/// What to do to have `order` carried out: an event to raise or none, and how long to wait then, seconds.
pub(in crate::app) fn plan(order: &Order) -> Vec<(Option<(EntityId, String)>, f32)> {
    let mut out = vec![(None, 1.0)];
    for gate in &order.gates {
        match gate {
            Gate::Seconds(s) => out.push((None, s.min(60.0) + 0.2)),
            Gate::Events(events) => {
                out.extend(events.iter().map(|e| (Some(e.clone()), 0.0)));
                out.push((None, 0.4));
            }
            Gate::Other => {}
        }
    }
    out.push((None, 1.5));
    out
}

fn gate_text(g: &GameplayWorld, gates: &[Gate]) -> String {
    let texts: Vec<String> = gates
        .iter()
        .map(|gate| match gate {
            Gate::Events(events) => events
                .iter()
                .map(|(o, e)| format!("{}.{e}", g.entity_name(*o).unwrap_or("?")))
                .collect::<Vec<_>>()
                .join(" and "),
            Gate::Seconds(s) => format!("{s} s"),
            Gate::Other => "a condition".to_owned(),
        })
        .collect();
    texts.join(", then ")
}

/// The way a clip takes a point that stands on its mover.
struct Way {
    seconds: f32,
    /// The farthest it gets from where it starts, and from there to its end.
    most: f32,
    end: Vec3,
    fastest: f32,
    /// The largest change of its speed in a thirtieth of a second, m/s.
    jolt: f32,
    /// The largest turn from the start, degrees.
    turn: f32,
}

fn way(g: &GameplayWorld, mover: EntityId, clip: usize, on: Vec3) -> Option<Way> {
    let anim = g.mover_clips(mover).get(clip)?;
    let seconds = ss2_game::mechanisms::mover_clip_seconds(anim, false);
    let first = g.mover_placed(mover, Some((clip, 0.0)))?;
    let start = first.transform_point3(on);
    let steps = ((seconds * 30.0).ceil() as usize).clamp(1, 9000);
    let dt = seconds / steps as f32;
    let (mut most, mut fastest, mut jolt, mut turn) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
    let mut last = start;
    let mut speed: Option<Vec3> = None;
    let (_, r0, _) = first.to_scale_rotation_translation();
    for i in 1..=steps {
        let m = g.mover_placed(mover, Some((clip, i as f32 * dt)))?;
        let p = m.transform_point3(on);
        most = most.max(p.distance(start));
        if dt > 0.0 {
            let v = (p - last) / dt;
            fastest = fastest.max(v.length());
            if let Some(before) = speed {
                jolt = jolt.max((v - before).length());
            }
            speed = Some(v);
        }
        let (_, r, _) = m.to_scale_rotation_translation();
        turn = turn.max(r.angle_between(r0).to_degrees());
        last = p;
    }
    Some(Way {
        seconds,
        most,
        end: last - start,
        fastest,
        jolt,
        turn,
    })
}

/// The places on a mover where a player can stand, in the mover's own frame, with how far each is from the nearest place
/// he cannot stand at.
pub(in crate::app) fn stands(d: &Driver, mover: EntityId) -> Vec<(Vec3, f32)> {
    let session = d.session();
    let g = session.gameplay();
    let physics = session.physics();
    let level = level_only();
    let Some(now) = g.mover_placed(mover, None) else {
        return Vec::new();
    };
    let mut tops: Vec<(Vec3, Vec3)> = Vec::new();
    for c in g.colliders() {
        let Some(part) = g.part_of(c.id) else {
            continue;
        };
        if g.mover_of_part(part) != Some(mover) {
            continue;
        }
        let bounds = c.shape.bounds_at(c.position);
        tops.push((bounds.min, bounds.max));
    }
    let mut seen: BTreeSet<(i32, i32, i32)> = BTreeSet::new();
    let mut found: Vec<Vec3> = Vec::new();
    let mut tried = 0;
    let on_it = |feet: Vec3| -> Option<Vec3> {
        let fields = g.barrier_set();
        let world = fields.around(physics, BarrierMover::Player);
        let mut walker = Walker::new(feet + Vec3::Y * 0.03);
        for _ in 0..20 {
            walker.step(
                &world,
                &WalkConfig::PROVISIONAL,
                session.scene().gravity,
                &WalkInput::default(),
                STEP,
            );
        }
        let part = walker.ground_collider().and_then(|c| g.part_of(c))?;
        (walker.grounded
            && g.mover_of_part(part) == Some(mover)
            && walker.position.distance(feet) < 0.3)
            .then_some(walker.position)
    };
    for (lo, hi) in &tops {
        let (nx, nz) = (
            ((hi.x - lo.x) / GRID).ceil() as i32,
            ((hi.z - lo.z) / GRID).ceil() as i32,
        );
        for ix in 0..=nx {
            for iz in 0..=nz {
                let x = (((lo.x + ix as f32 * GRID) / GRID).round() * GRID).clamp(lo.x, hi.x);
                let z = (((lo.z + iz as f32 * GRID) / GRID).round() * GRID).clamp(lo.z, hi.z);
                let key = (
                    (x / GRID).round() as i32,
                    (hi.y / 0.3).round() as i32,
                    (z / GRID).round() as i32,
                );
                if tried > MOST_STANDS || !seen.insert(key) {
                    continue;
                }
                tried += 1;
                let top = Vec3::new(x, hi.y + 0.05, z);
                let covered = Ray::new(top, Vec3::Y)
                    .and_then(|r| physics.raycast(&r, PLAYER_HULL_HEIGHT, &level))
                    .is_some();
                if covered {
                    continue;
                }
                if let Some(at) = on_it(top) {
                    found.push(at);
                }
            }
        }
    }
    let inverse = now.inverse();
    let near = |p: Vec3| {
        found
            .iter()
            .any(|q| flat(*q, p) < GRID * 0.75 && (q.y - p.y).abs() < 0.6)
    };
    found
        .iter()
        .map(|&p| {
            let mut edge = 6.0_f32;
            for k in 0..16 {
                let a = k as f32 * std::f32::consts::TAU / 16.0;
                let mut r = GRID;
                while r < edge {
                    if !near(p + Vec3::new(a.cos() * r, 0.0, a.sin() * r)) {
                        edge = r;
                        break;
                    }
                    r += GRID;
                }
            }
            (inverse.transform_point3(p), edge)
        })
        .collect()
}

/// The share of the places that lie at the height of `place`: the floor of a lift has most of them, the beams over it few.
pub(in crate::app) fn floor_share(stands: &[(Vec3, f32)], place: Vec3) -> f32 {
    let level = stands.iter().filter(|(p, _)| (p.y - place.y).abs() < 0.6);
    level.count() as f32 / stands.len().max(1) as f32
}

fn level_only() -> QueryFilter {
    QueryFilter {
        mask: Layers::PLATFORM,
        ..QueryFilter::default()
    }
}

/// The static models whose own hulls a clip moves: what stands on one is not carried by a mover.
fn list_hulls(g: &GameplayWorld, level: &str) {
    let parts: Vec<(usize, EntityId, String)> = (0..g.mover_part_count())
        .filter_map(|i| {
            let (entity, model, hulls) = g.mover_part_about(i)?;
            let file = model.rsplit(['/', '\\']).next().unwrap_or(model);
            hulls.then_some((i, entity?, file.to_owned()))
        })
        .collect();
    let models: BTreeSet<EntityId> = parts.iter().map(|(_, id, _)| *id).collect();
    let all = orders_of(g, &models);
    for (index, id, file) in parts {
        let mut clips: BTreeMap<Option<String>, String> = BTreeMap::new();
        clips.insert(None, "as the level has it".to_owned());
        for order in all.iter().filter(|o| o.mover == id) {
            let text = format!("{} after [{}]", order.command, gate_text(g, &order.gates));
            clips.entry(order.clip.clone()).or_insert(text);
        }
        for (clip, how) in clips {
            let Some((way, size, seconds)) = g.part_hull_way(index, clip.as_deref()) else {
                continue;
            };
            if way.length() < LEAST_WAY {
                continue;
            }
            eprintln!(
                "LIFT HULL {level} {}#{} {clip:?}: a hull of {} goes {}, {seconds:.1} s, {file} at {}; {how}",
                g.entity_name(id).unwrap_or("?"),
                id.index(),
                at(size),
                at(way),
                at(g.mover_part_matrix(index).transform_point3(Vec3::ZERO)),
            );
        }
    }
}

/// What he does on the way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Doing {
    Still,
    Walks,
    Jumps,
    Edge,
    /// A save in the middle, loaded into another game at once.
    Saves,
    /// Killed in the middle.
    Dies,
    /// He stands beside it as it goes.
    Late,
}

impl Doing {
    const ALL: [(&'static str, Self); 7] = [
        ("still", Self::Still),
        ("walk", Self::Walks),
        ("jump", Self::Jumps),
        ("edge", Self::Edge),
        ("save", Self::Saves),
        ("die", Self::Dies),
        ("late", Self::Late),
    ];
}

/// What came of one ride.
struct Ridden {
    verdict: String,
    /// Which clips of the mover ran on the way.
    clips: BTreeSet<String>,
    /// Where he ended.
    feet: Vec3,
    /// Whether the ride went at all.
    went: bool,
    line: String,
}

struct Lift<'a> {
    d: Driver,
    level: &'a str,
    mover: EntityId,
    order: Order,
    /// The places on it, in its frame.
    stands: Vec<(Vec3, f32)>,
    /// What was done to it by hand before.
    moved: &'static str,
}

impl Lift<'_> {
    fn g(&self) -> &GameplayWorld {
        self.d.session().gameplay()
    }

    fn placed(&self) -> Mat4 {
        self.g()
            .mover_placed(self.mover, None)
            .unwrap_or(Mat4::IDENTITY)
    }

    /// Which clip runs on it now and for how long: `None` while it stands.
    fn runs(&self) -> Option<(String, f64)> {
        let m = self.g().mover(self.mover)?;
        let clip = self.g().mover_clip(self.mover)?;
        let over = !m.looping && m.clock() > f64::from(m.anim_len);
        (m.state == ss2_game::mechanisms::MoverState::Moving && !over)
            .then(|| (clip.name.to_string(), m.clock()))
    }

    /// Whether he stands on one of its parts.
    fn aboard(&self) -> bool {
        let part = self.d.session().stands_on_part();
        part.is_some_and(|p| self.g().mover_of_part(p) == Some(self.mover))
    }

    /// Whether the clip asked for is the one that runs.
    fn goes(&self) -> bool {
        self.runs().is_some_and(|(clip, _)| {
            self.order
                .clip
                .as_ref()
                .is_none_or(|c| c.eq_ignore_ascii_case(&clip))
        })
    }

    /// The best place to stand: in the areas its script waits for, else on its floor and far from the edges.
    fn middle(&self) -> Option<Vec3> {
        let now = self.placed();
        let areas: Vec<_> = self
            .order
            .gates
            .iter()
            .flat_map(|gate| match gate {
                Gate::Events(e) => e.clone(),
                _ => Vec::new(),
            })
            .filter_map(|(o, _)| self.g().trigger_areas().find(|(id, _)| *id == o))
            .collect();
        let value = |(local, edge): &(Vec3, f32)| {
            let feet = now.transform_point3(*local);
            let toucher_hull = PlayerHull::standing(feet);
            let toucher = Toucher::player(player_entity_id(0), &toucher_hull);
            let inside = areas.iter().any(|(_, a)| a.touches(&toucher));
            edge.min(3.0)
                + 4.0 * floor_share(&self.stands, *local)
                + if inside { 10.0 } else { 0.0 }
        };
        self.stands
            .iter()
            .max_by(|a, b| value(a).total_cmp(&value(b)))
            .map(|(p, _)| *p)
    }
}

/// Whether a script waits for `event` of `object` now.
pub(in crate::app) fn listens(g: &GameplayWorld, object: EntityId, event: &str) -> bool {
    let awaited = g.macros().awaited_events();
    awaited.iter().any(|(o, e)| *o == object && e == event)
}

/// The frame of a player who cannot be hurt and has no enemies near him.
fn quiet_frame(d: &mut Driver) -> bool {
    if d.frames.is_multiple_of(20) && d.on_level() {
        for (id, _) in d.enemies() {
            super::super::arrive::kill(d, id);
        }
    }
    d.frame()
}

fn jump_key(d: &Driver) -> KeyCode {
    d.a.controls
        .keys()
        .bindings(crate::controls::JUMP)
        .iter()
        .find_map(|b| match b {
            ss2_platform_api::Binding::Key(key) => Some(*key),
            _ => None,
        })
        .unwrap_or(KeyCode::Space)
}

/// Play a clip of the lift to its end by hand, the player waiting where he is.
fn play_out(lift: &mut Lift<'_>, clip: &str, seconds: f32) {
    let mover = lift.mover;
    let session = &mut lift.d.playing_mut().session;
    session
        .gameplay_mut()
        .mover_play_named(mover, Some(clip), false);
    let end = lift.d.time() + seconds + 0.2;
    while lift.d.time() < end && lift.d.on_level() {
        quiet_frame(&mut lift.d);
    }
}

/// The lift where its clip begins, with the places to stand on it.
fn made_ready<'a>(level: &'a str, chapter: &str, mover: EntityId, order: &Order) -> Lift<'a> {
    let mut lift = Lift {
        d: quiet_start(level, Some(chapter)),
        level,
        mover,
        order: order.clone(),
        stands: Vec::new(),
        moved: "",
    };
    if bring_it(&mut lift) {
        lift.moved = "brought to its start by hand, ";
    }
    lift.stands = stands(&lift.d, mover);
    if lift.stands.is_empty() {
        // It may be under something as it begins and come out: what can be stood on at its end.
        let g = lift.g();
        let clip = order.clip.clone().unwrap_or_default();
        let clips = g.mover_clips(mover);
        let len = clips
            .iter()
            .find(|a| a.name.eq_ignore_ascii_case(&clip))
            .map_or(0.0, |a| ss2_game::mechanisms::mover_clip_seconds(a, false));
        if len > 0.05 && len < 60.0 {
            play_out(&mut lift, &clip, len);
            lift.stands = stands(&lift.d, mover);
            lift.moved = "played once by hand before, ";
        }
    }
    lift
}

/// A clip that begins somewhere else than where the lift is now is ridden from there: the clip that ends there is
/// played first, by hand. Whether the lift had to be moved.
fn bring_it(lift: &mut Lift<'_>) -> bool {
    let (mover, wanted) = (lift.mover, lift.order.clip.clone().unwrap_or_default());
    let on = Vec3::ZERO;
    let g = lift.g();
    let clips = g.mover_clips(mover);
    let Some(index) = clips
        .iter()
        .position(|a| a.name.eq_ignore_ascii_case(&wanted))
    else {
        return false;
    };
    let pose = |at: (usize, f32)| {
        g.mover_placed(mover, Some(at))
            .map_or(Vec3::ZERO, |m| m.transform_point3(on))
    };
    let start = pose((index, 0.0));
    if start.distance(lift.placed().transform_point3(on)) < 0.3 {
        return false;
    }
    let before = (0..clips.len())
        .filter(|&i| i != index)
        .map(|i| {
            let len = ss2_game::mechanisms::mover_clip_seconds(&clips[i], false);
            (i, len, pose((i, len)).distance(start))
        })
        .filter(|(_, _, d)| *d < 0.5)
        .min_by(|a, b| a.2.total_cmp(&b.2));
    let Some((i, len, _)) = before else {
        return false;
    };
    let name = clips[i].name.to_string();
    play_out(lift, &name, len);
    true
}

/// Raise what the script waits for, one gate after another, until the clip runs. How it was started, or `None`.
fn start_it(lift: &mut Lift<'_>, each: &mut dyn FnMut(&mut Lift<'_>)) -> Option<String> {
    let mut run = |lift: &mut Lift<'_>, seconds: f32| {
        let end = lift.d.time() + seconds;
        while lift.d.time() < end && !lift.goes() && lift.d.on_level() {
            quiet_frame(&mut lift.d);
            each(lift);
        }
        lift.goes()
    };
    // A lift that was brought to its start by hand told its script so: what the script waits for by the clock is waited for.
    let clock: f32 = lift
        .order
        .gates
        .iter()
        .map(|g| match g {
            Gate::Seconds(s) if !lift.moved.is_empty() => s.min(10.0),
            _ => 0.0,
        })
        .sum();
    if run(lift, clock + 1.0) {
        return Some("by itself (he only stood there)".to_owned());
    }
    let (mut raised, mut missed) = (Vec::<String>::new(), Vec::<String>::new());
    for gate in lift.order.gates.clone() {
        match gate {
            Gate::Seconds(s) => {
                if run(lift, s.min(60.0) + 0.2) {
                    break;
                }
            }
            Gate::Events(events) => {
                for (object, name) in events {
                    let what = format!("{}.{name}", lift.g().entity_name(object).unwrap_or("?"));
                    if !listens(lift.g(), object, &name) {
                        missed.push(what);
                        continue;
                    }
                    raised.push(what);
                    lift.d
                        .playing_mut()
                        .session
                        .gameplay_mut()
                        .send_event_after(
                            GameEvent::Named {
                                name,
                                object: Some(object),
                            },
                            0.0,
                        );
                }
                if run(lift, 0.4) {
                    break;
                }
            }
            Gate::Other => raised.push("a condition".to_owned()),
        }
        if !lift.d.on_level() {
            return None;
        }
    }
    if lift.goes() || run(lift, 1.5) {
        return Some(if raised.is_empty() {
            "by itself (he only stood there)".to_owned()
        } else {
            format!("after {}", raised.join(", "))
        });
    }
    // By hand: the way itself is still looked at.
    let (mover, clip, looping) = (
        lift.mover,
        lift.order.clip.clone(),
        matches!(lift.order.command.as_str(), "PlayAnimLoop" | "Start"),
    );
    lift.d
        .playing_mut()
        .session
        .gameplay_mut()
        .mover_play_named(mover, clip.as_deref(), looping);
    quiet_frame(&mut lift.d);
    each(lift);
    lift.goes().then(|| {
        format!(
            "BY HAND (raised [{}], nobody listened for [{}])",
            raised.join(", "),
            missed.join(", ")
        )
    })
}

/// Ride it once.
#[allow(clippy::too_many_lines)]
fn ride(
    lift: &mut Lift<'_>,
    doing: Doing,
    most_seconds: f32,
    trace: Option<u32>,
) -> Option<Ridden> {
    let middle = lift.middle()?;
    // The edge of the floor he stands on.
    let edge = lift
        .stands
        .iter()
        .filter(|(p, _)| (p.y - middle.y).abs() < 0.6)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(p, _)| *p)?;
    let mut place = if doing == Doing::Edge { edge } else { middle };
    let began = lift.placed();
    if trace.is_some() {
        map_of(&lift.stands, place);
    }
    // Where he waits: on it, or beside it.
    let board = began.transform_point3(place);
    let mut at = board;
    if doing == Doing::Late {
        at = beside(&lift.d, lift.mover, board)?;
    }
    lift.d.teleport(at + Vec3::Y * 0.02);
    for _ in 0..20 {
        quiet_frame(&mut lift.d);
    }
    if doing != Doing::Late && !lift.aboard() {
        return Some(Ridden {
            verdict: "could not stand on it".into(),
            clips: BTreeSet::new(),
            feet: lift.d.session().feet(),
            went: false,
            line: format!(
                "he is at {}, his place {}",
                super::at(lift.d.session().feet()),
                super::at(lift.placed().transform_point3(place))
            ),
        });
    }
    if doing != Doing::Late {
        place = lift
            .placed()
            .inverse()
            .transform_point3(lift.d.session().feet());
    }
    let deaths = lift.d.session().deaths();
    let start_time = lift.d.time();
    let (mut most_off, mut most_off_at) = (0.0_f32, String::new());
    let mut left: Option<String> = None;
    let mut away = 0;
    let mut air = 0;
    let mut jumped_away: Option<String> = None;
    let mut last = lift.d.session().feet();
    let mut last_at = lift.placed();
    let mut camera = 0;
    let mut inside = 0;
    let mut clips: BTreeSet<String> = BTreeSet::new();
    let mut fastest = 0.0_f32;
    let still = matches!(
        doing,
        Doing::Still | Doing::Edge | Doing::Jumps | Doing::Saves
    );
    let jump = jump_key(&lift.d);
    let mut goal: Option<Vec3> = None;
    let mut dice = 7_u64;
    let mut look = |lift: &mut Lift<'_>| {
        if !lift.d.on_level() {
            return;
        }
        let feet = lift.d.session().feet();
        let now = lift.placed();
        let expected = now.transform_point3(place);
        let was = last_at.transform_point3(place);
        let t = lift.d.time() - start_time;
        if let Some((clip, _)) = lift.runs() {
            clips.insert(clip);
        }
        fastest = fastest.max(expected.distance(was) * 60.0);
        if lift.g().current_camera().is_some() {
            camera += 1;
        }
        if feet.distance(last) > 3.0 && jumped_away.is_none() && lift.d.session().deaths() == deaths
        {
            jumped_away = Some(format!(
                "put from {} to {} at {t:.1} s",
                super::at(last),
                super::at(feet)
            ));
        }
        if doing != Doing::Late {
            if lift.aboard() {
                away = 0;
                air = 0;
            } else if lift.d.session().grounded() {
                away += 1;
            } else {
                air += 1;
            }
            // Off it: on other ground for a tenth of a second, or in the air for longer than a jump.
            if left.is_none() && (away > 6 || air > 66) {
                left = Some(format!(
                    "at {t:.1} s: he at {}, his place at {} (it goes {:.1} m/s)",
                    super::at(feet),
                    super::at(expected),
                    expected.distance(was) * 60.0
                ));
            }
            if still && (doing != Doing::Jumps || lift.aboard()) {
                let off = feet.distance(expected);
                if off > most_off {
                    most_off = off;
                    most_off_at = format!("{t:.1} s");
                }
            }
        }
        if in_wall(&lift.d, feet) {
            inside += 1;
        }
        if trace.is_some_and(|n| ((t * 60.0).round() as u32).is_multiple_of(n.max(1))) {
            eprintln!(
                "LIFT TRACE {t:.2} he {} v {} {} place {} ({:.2} off) clip {:?} part {:?} under him {}",
                super::at2(feet),
                super::at((feet - last) * 60.0),
                if lift.d.session().grounded() {
                    "ground"
                } else {
                    "air"
                },
                super::at2(expected),
                feet.distance(expected),
                lift.runs(),
                lift.d.session().stands_on_part(),
                under(&lift.d, feet),
            );
        }
        // What he does for the next frame.
        match doing {
            Doing::Jumps => {
                let phase = lift.d.frames % 60;
                if phase == 0 || phase == 3 {
                    lift.d.key(jump, phase == 0);
                }
            }
            Doing::Walks => {
                let arrived = goal.is_none_or(|g| flat(now.transform_point3(g), feet) < 0.4);
                if arrived || lift.d.frames.is_multiple_of(90) {
                    let far: Vec<Vec3> = lift
                        .stands
                        .iter()
                        .filter(|(_, e)| *e > 1.2)
                        .map(|(p, _)| *p)
                        .collect();
                    dice = dice.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                    goal = far.get((dice >> 33) as usize % far.len().max(1)).copied();
                }
                if let Some(g) = goal {
                    let to = now.transform_point3(g);
                    let eye = lift.d.session().camera().position;
                    lift.d
                        .playing_mut()
                        .session
                        .look_at(Vec3::new(to.x, eye.y, to.z));
                    lift.d.set_walking(true);
                }
            }
            _ => {}
        }
        last = lift.d.session().feet();
        last_at = now;
    };
    let started = start_it(lift, &mut look);
    let Some(started) = started else {
        if lift.d.on_level() {
            lift.d.set_walking(false);
        }
        return Some(Ridden {
            verdict: "never started".into(),
            clips: BTreeSet::new(),
            feet: last,
            went: false,
            line: String::new(),
        });
    };
    let gone_at = lift.d.time();
    let len = lift.g().mover(lift.mover).map_or(0.0, |m| m.anim_len);
    let mut rest = 0;
    let mut middle_done = false;
    let mut notes = String::new();
    let mut other: Option<Driver> = None;
    let mut back: Option<f32> = None;
    let mut gone = 0.0_f32;
    let wait = if doing == Doing::Late { 100 } else { 1 };
    while lift.d.time() - gone_at < most_seconds && lift.d.on_level() {
        quiet_frame(&mut lift.d);
        if let Some(o) = &mut other {
            quiet_frame(o);
        }
        look(lift);
        let moving = lift.runs().is_some();
        rest = if moving { 0 } else { rest + 1 };
        let t = lift.d.time() - gone_at;
        if !middle_done && t > (len * 0.5).min(most_seconds * 0.5) {
            middle_done = true;
            match doing {
                Doing::Saves => match lift.d.session().save_state() {
                    Ok(bytes) => {
                        let chapter = lift
                            .g()
                            .current_chapter()
                            .and_then(|c| lift.g().entity_name(c))
                            .map(str::to_owned);
                        let mut o =
                            Driver::start_at(lift.level, chapter.as_deref()).expect("game data");
                        o.solid_doors();
                        if let Err(e) = o.playing_mut().session.load_state(&bytes) {
                            notes = format!("; the save did not load: {e:?}");
                        } else {
                            other = Some(o);
                        }
                    }
                    Err(e) => notes = format!("; it did not save: {e:?}"),
                },
                Doing::Dies => {
                    lift.d.top_up = false;
                    lift.d.playing_mut().session.hurt_by_world(10_000.0);
                    let before = lift.d.session().deaths();
                    for _ in 0..600 {
                        lift.d.frame();
                        if lift.d.session().deaths() > before
                            && lift.d.session().vitals().is_alive()
                        {
                            break;
                        }
                    }
                    lift.d.top_up = true;
                    for _ in 0..40 {
                        quiet_frame(&mut lift.d);
                    }
                    break;
                }
                _ => {}
            }
        }
        if doing == Doing::Late {
            // Back where he could have boarded it.
            let away = lift.placed().transform_point3(place).distance(board);
            gone = gone.max(away);
            if gone > LEAST_WAY && away < 0.4 {
                back = Some(t);
                break;
            }
        }
        // A pass of a loop is a ride; a script may send it on at its end, so a moment longer.
        let looping = lift.g().mover(lift.mover).is_some_and(|m| m.looping);
        if (looping && t > len.max(1.0) && doing != Doing::Late) || rest > 90 * wait {
            break;
        }
    }
    if lift.d.on_level() {
        lift.d.set_walking(false);
        lift.d.key(jump, false);
    }
    if !lift.d.on_level() {
        return Some(Ridden {
            verdict: "the level ended".into(),
            clips,
            feet: last,
            went: true,
            line: format!("started {started}; left the lift: {left:?}"),
        });
    }
    // The last jump comes down.
    for _ in 0..45 {
        quiet_frame(&mut lift.d);
        if !lift.d.on_level() {
            break;
        }
    }
    let feet = lift.d.session().feet();
    let expected = lift.placed().transform_point3(place);
    let off = feet.distance(expected);
    let died = lift.d.session().deaths() > deaths;
    let took = lift.d.time() - gone_at;
    let verdict = match doing {
        Doing::Dies => {
            let pose = lift.placed().transform_point3(place);
            format!(
                "after the death he stands at {}, the lift's place is {:.1} m from where he got on, {}",
                super::at(feet),
                pose.distance(board),
                if lift.runs().is_some() {
                    "it moves"
                } else {
                    "it rests"
                }
            )
        }
        Doing::Late => match back {
            Some(t) => format!("comes back after {t:.1} s"),
            None => format!(
                "does not come back in {took:.0} s, stands {:.1} m away",
                expected.distance(board)
            ),
        },
        _ if died => "DIED".to_owned(),
        _ if lift.aboard() && (doing == Doing::Walks || off < SLIPPED) => "carried".to_owned(),
        _ if jumped_away.is_some() => "moved elsewhere by the level".to_owned(),
        _ if lift.aboard() => format!("carried, but slid {off:.1} m"),
        _ => {
            let under = expected.y - feet.y;
            if under > 1.0 && flat(feet, expected) < 1.5 {
                "PUSHED THROUGH or left under it".to_owned()
            } else {
                format!("OFF IT ({off:.1} m)")
            }
        }
    };
    if let (Doing::Saves, Some(o)) = (doing, &mut other) {
        for _ in 0..45 {
            quiet_frame(o);
        }
        let (a, b) = (feet, o.session().feet());
        notes += &format!(
            "; the loaded game ends {:.2} m from this one, {}",
            a.distance(b),
            if o.session()
                .stands_on_part()
                .is_some_and(|p| o.session().gameplay().mover_of_part(p) == Some(lift.mover))
            {
                "on it"
            } else {
                "NOT ON IT"
            }
        );
    }
    let line = format!(
        "{}started {started}; {took:.1} s, top {fastest:.1} m/s; from {} he ended at {}, his place at {} ({off:.2} m off, at most {most_off:.2} at {most_off_at}){}{}{}{}{notes}",
        lift.moved,
        super::at(at),
        super::at(feet),
        super::at(expected),
        left.map(|l| format!("; off it {l}")).unwrap_or_default(),
        jumped_away.map(|l| format!("; {l}")).unwrap_or_default(),
        if inside > 0 {
            format!("; {inside} frames in a wall")
        } else {
            String::new()
        },
        if camera > 0 {
            format!("; {camera} frames of a camera")
        } else {
            String::new()
        },
    );
    Some(Ridden {
        verdict,
        clips,
        feet,
        went: true,
        line,
    })
}

/// The places to stand at the height of `place`, drawn from above for the trace: how far each is from the edge.
fn map_of(stands: &[(Vec3, f32)], place: Vec3) {
    let cell = |v: f32| (v / GRID).round() as i32;
    let level: BTreeMap<(i32, i32), f32> = stands
        .iter()
        .filter(|(p, _)| (p.y - place.y).abs() < 0.6)
        .map(|(p, edge)| ((cell(p.z), cell(p.x)), *edge))
        .collect();
    let (mut low, mut high) = (cell(place.x), cell(place.x));
    for &(_, x) in level.keys() {
        (low, high) = (low.min(x), high.max(x));
    }
    let rows: BTreeSet<i32> = level.keys().map(|k| k.0).collect();
    eprintln!(
        "LIFT MAP {} of {} places, he at {}",
        level.len(),
        stands.len(),
        super::at(place)
    );
    for z in rows {
        let row: String = (low..=high)
            .map(|x| match level.get(&(z, x)) {
                _ if (z, x) == (cell(place.z), cell(place.x)) => '@',
                Some(edge) => char::from_digit(*edge as u32, 10).unwrap_or('9'),
                None => ' ',
            })
            .collect();
        eprintln!("LIFT MAP z {:6.1} |{row}|", z as f32 * GRID);
    }
}

/// What a body at `feet` comes down on, for the trace: how far under the feet, the surface's normal, its part.
fn under(d: &Driver, feet: Vec3) -> String {
    let (session, up) = (d.session(), 0.6);
    let cfg = WalkConfig::PROVISIONAL;
    let body = Shape::Sphere { radius: cfg.radius };
    let centre = Vec3::Y * (cfg.radius + up);
    session
        .physics()
        .shapecast(
            &body,
            feet + centre,
            Vec3::NEG_Y * 3.0,
            &QueryFilter::default(),
        )
        .ok()
        .flatten()
        .map_or("nothing".into(), |h| {
            format!(
                "{:.2} m {} part {:?}{}",
                h.distance - up,
                super::at2(h.normal),
                h.collider.and_then(|c| session.gameplay().part_of(c)),
                if h.started_overlapping { " INSIDE" } else { "" }
            )
        })
}

/// Whether the body of a player at `feet` is in a wall of the level.
fn in_wall(d: &Driver, feet: Vec3) -> bool {
    let session = d.session();
    let arena = Arena::new(
        session.physics(),
        session.gameplay(),
        session.scene().gravity,
        level_only(),
    );
    arena.inside(feet, false)
}

/// A place off the mover that he walks to from `board`.
pub(in crate::app) fn beside(d: &Driver, mover: EntityId, board: Vec3) -> Option<Vec3> {
    let f = around(d, board, 60, None);
    f.nodes
        .iter()
        .map(|n| n.at)
        .filter(|p| !on_mover(d, mover, *p))
        .min_by(|a, b| a.distance(board).total_cmp(&b.distance(board)))
}

/// Whether a body at `feet` would stand on `mover`.
fn on_mover(d: &Driver, mover: EntityId, feet: Vec3) -> bool {
    let g = d.session().gameplay();
    Ray::new(feet + Vec3::Y * 0.4, Vec3::NEG_Y)
        .and_then(|r| d.session().physics().raycast(&r, 1.0, &level_only()))
        .and_then(|h| h.collider)
        .and_then(|c| g.part_of(c))
        .and_then(|p| g.mover_of_part(p))
        == Some(mover)
}

/// A small flood from `from`, towards `to` when there is one.
fn around(d: &Driver, from: Vec3, cap: usize, to: Option<Vec3>) -> Flood {
    let session = d.session();
    let g = session.gameplay();
    let fields = g.barrier_set();
    let world = fields.around(session.physics(), BarrierMover::Player);
    let arena = Arena::new(&world, g, session.scene().gravity, level_only());
    let goal = to.map(|place| {
        move |feet: Vec3| flat(feet, place) < GOAL_ACROSS && (feet.y - place.y).abs() < GOAL_UP
    });
    flood(
        &arena,
        &[from],
        &Params {
            cell: 1.0,
            dirs: 16,
            cap,
            hows: &[How::Walk, How::Jump, How::RunJump],
            region: None,
            goal: goal.as_ref().map(|g| g as &dyn Fn(Vec3) -> bool),
            goal_in_air: false,
            toward: to,
        },
    )
}

/// One chapter's start: its place, what its scripts wait for and which clips run.
struct Start {
    name: String,
    place: Vec3,
    awaited: Vec<(EntityId, String)>,
    running: BTreeSet<EntityId>,
}

fn quiet_start(level: &str, chapter: Option<&str>) -> Driver {
    let mut d = Driver::start_at(level, chapter).expect("game data");
    d.solid_doors();
    d.refill_to_the_most();
    for _ in 0..40 {
        quiet_frame(&mut d);
    }
    d
}

/// `SS2_LIFTS_LEVEL` names levels (commas) or `all`; `SS2_LIFTS_PART=i/n` takes every n-th. See `docs/SCENARIOS.md`.
#[test]
fn every_lift_carries_him() {
    let (Ok(dir), Ok(levels)) = (
        ss2_testkit::game_data_dir(),
        std::env::var("SS2_LIFTS_LEVEL"),
    ) else {
        eprintln!("skipped: no game data, or no level asked for");
        return;
    };
    ss2_core::logging::init_for_tests();
    let hows = std::env::var("SS2_LIFTS_HOW").unwrap_or_else(|_| "still".to_owned());
    let hows: Vec<(&str, Doing)> = Doing::ALL
        .into_iter()
        .filter(|(n, _)| hows == "all" || hows.split(',').any(|h| h == *n))
        .collect();
    let only = std::env::var("SS2_LIFTS_ONLY").ok();
    let only_clip = std::env::var("SS2_LIFTS_CLIP").ok();
    let from_chapter = std::env::var("SS2_LIFTS_CHAPTER").ok();
    let most_seconds = asked("SS2_LIFTS_SECONDS", 120) as f32;
    let flood_cap = asked("SS2_LIFTS_FLOOD", 200);
    let trace = std::env::var("SS2_LIFTS_TRACE")
        .ok()
        .and_then(|n| n.parse().ok());
    for level in super::super::sweep::asked_levels(&dir, &levels, "SS2_LIFTS_PART") {
        let clock = Instant::now();
        // What each chapter's start looks like to the scripts.
        let first = quiet_start(&level, None);
        let chain: Vec<String> = {
            let g = first.session().gameplay();
            g.chapter_chain()
                .into_iter()
                .filter_map(|id| g.entity_name(id).map(str::to_owned))
                .collect()
        };
        let mut starts: Vec<Start> = Vec::new();
        for name in &chain {
            let d = quiet_start(&level, Some(name));
            let g = d.session().gameplay();
            starts.push(Start {
                name: name.clone(),
                place: d.session().feet(),
                awaited: g.macros().awaited_events(),
                running: g
                    .movers()
                    .filter(|(_, m)| m.state == ss2_game::mechanisms::MoverState::Moving)
                    .map(|(id, _)| id)
                    .collect(),
            });
        }
        let all = orders(first.session().gameplay());
        // One order for each clip of each mover: the one whose first event some chapter listens for.
        let mut known: BTreeMap<(EntityId, String), Vec<Order>> = BTreeMap::new();
        for order in all {
            let clip = order.clip.clone().unwrap_or_default();
            known.entry((order.mover, clip)).or_default().push(order);
        }
        list_hulls(first.session().gameplay(), &level);
        let mut done: BTreeSet<(EntityId, String)> = BTreeSet::new();
        let (mut rides, mut decoration) = (0, 0);
        for ((mover, clip), choices) in &known {
            let g = first.session().gameplay();
            let name = format!("{}#{}", g.entity_name(*mover).unwrap_or("?"), mover.index());
            if only.as_ref().is_some_and(|o| !name.starts_with(o.as_str())) {
                continue;
            }
            if only_clip.as_ref().is_some_and(|c| c != clip) {
                continue;
            }
            let Some(index) = g
                .mover_clips(*mover)
                .iter()
                .position(|a| a.name.eq_ignore_ascii_case(clip))
            else {
                eprintln!("LIFT NO CLIP {level} {name} {clip:?}: its set has none of that name");
                continue;
            };
            // The chapter: the one whose start listens for the first event of an order, the nearest of those.
            let part = (0..g.mover_part_count()).find(|&p| g.mover_of_part(p) == Some(*mover));
            let place = part
                .map(|p| g.mover_part_matrix(p))
                .or_else(|| g.mover_placed(*mover, None))
                .unwrap_or(Mat4::IDENTITY)
                .transform_point3(Vec3::ZERO);
            let mut best: Option<(f32, usize, &Order)> = None;
            for order in choices {
                for (i, s) in starts.iter().enumerate() {
                    let first_events = order.gates.iter().find_map(|gate| match gate {
                        Gate::Events(e) if !e.is_empty() => Some(e),
                        _ => None,
                    });
                    let listens = first_events.is_none_or(|e| {
                        e.iter().any(|(o, n)| s.awaited.contains(&(*o, n.clone())))
                    });
                    let runs = first_events.is_none() && s.running.contains(mover);
                    // Its script belongs to a chapter: that one's start.
                    let own = first_events.is_some_and(|e| {
                        e.iter().any(|(o, n)| {
                            n == "Started" && g.entity_name(*o) == Some(s.name.as_str())
                        })
                    });
                    let worth = s.place.distance(place) - if own { 1_000_000.0 } else { 0.0 }
                        + if listens { 0.0 } else { 100_000.0 }
                        + if runs || first_events.is_some() {
                            0.0
                        } else {
                            50_000.0
                        };
                    if from_chapter.as_ref().is_none_or(|c| *c == s.name)
                        && best.is_none_or(|(w, _, _)| worth < w)
                    {
                        best = Some((worth, i, order));
                    }
                }
            }
            let Some((_, chapter, order)) = best else {
                continue;
            };
            let model = (0..g.mover_part_count())
                .filter(|&p| g.mover_of_part(p) == Some(*mover))
                .filter_map(|p| g.mover_part_about(p).map(|(_, m, _)| m))
                .map(|m| m.rsplit(['/', '\\']).next().unwrap_or(m).to_owned())
                .collect::<BTreeSet<_>>();
            let head = format!("{level} {name} {clip:?} from {}", chain[chapter]);
            // A mover that carries nothing solid is not looked at.
            let ready = part.map(|_| made_ready(&level, &chain[chapter], *mover, order));
            let places = ready.as_ref().map_or(0, |l| l.stands.len());
            let middle = ready.as_ref().and_then(Lift::middle).unwrap_or(Vec3::ZERO);
            let Some(way) = way(g, *mover, index, middle) else {
                continue;
            };
            let far = way.most;
            let class = if places == 0 {
                "DECORATION"
            } else if far < LEAST_WAY {
                "HARDLY MOVES"
            } else {
                "RIDE"
            };
            eprintln!(
                "LIFT {class} {head}: {} by {} of {} after [{}]; way {:.1} m to ({:.1}, {:.1}, {:.1}), {:.1} s, top {:.1} m/s, jolt {:.1} m/s, turns {:.0} deg; {} places to stand, at {}; {} scripts play it; {:?}",
                order.command,
                order.function,
                g.entity_name(order.script).unwrap_or("?"),
                gate_text(g, &order.gates),
                way.most,
                way.end.x,
                way.end.y,
                way.end.z,
                way.seconds,
                way.fastest,
                way.jolt,
                way.turn,
                places,
                at(place),
                choices.len(),
                model.iter().take(4).collect::<Vec<_>>(),
            );
            if class != "RIDE" {
                decoration += 1;
                continue;
            }
            rides += 1;
            for (word, doing) in &hows {
                if done.contains(&(*mover, clip.clone()))
                    && *doing == Doing::Still
                    && only.is_none()
                {
                    eprintln!("LIFT SEEN {head} {word}: ridden with another clip of it");
                    continue;
                }
                let mut lift = made_ready(&level, &chain[chapter], *mover, order);
                if lift.stands.is_empty() {
                    eprintln!("LIFT {word} {head}: NO PLACE TO STAND at this chapter's start");
                    continue;
                }
                let Some(r) = ride(&mut lift, *doing, most_seconds, trace) else {
                    eprintln!("LIFT {word} {head}: no place found beside it");
                    continue;
                };
                if *doing == Doing::Still && r.went {
                    done.extend(r.clips.iter().map(|c| (*mover, c.clone())));
                }
                let after = if lift.d.on_level() && flood_cap > 0 && *doing != Doing::Dies {
                    let next = {
                        let g = lift.g();
                        let current = g.current_chapter();
                        let ids = g.chapter_chain();
                        let i = ids.iter().position(|c| Some(*c) == current).unwrap_or(0);
                        ids.get(i + 1).and_then(|c| {
                            Some((g.entity_name(*c)?.to_owned(), g.chapter_position(*c)?))
                        })
                    };
                    let f = around(&lift.d, r.feet, flood_cap, next.as_ref().map(|(_, p)| *p));
                    let off = f
                        .nodes
                        .iter()
                        .filter(|n| !on_mover(&lift.d, *mover, n.at))
                        .count();
                    let near = next.as_ref().map(|(n, p)| {
                        let nearest = f
                            .nodes
                            .iter()
                            .map(|c| c.at.distance(*p))
                            .fold(f32::MAX, f32::min);
                        format!(
                            "{n} {}",
                            if f.met {
                                "reached".to_owned()
                            } else {
                                format!("{nearest:.0} m")
                            }
                        )
                    });
                    format!(
                        "; walks to {off} cells off it of {}{}, next {}",
                        f.nodes.len(),
                        if f.capped { " (cap)" } else { "" },
                        near.unwrap_or_else(|| "none".into())
                    )
                } else {
                    String::new()
                };
                eprintln!(
                    "LIFT {word} {head}: {}; {}{after}; clips {:?}",
                    r.verdict, r.line, r.clips
                );
            }
        }
        eprintln!(
            "LIFTS DONE {level}: {rides} clips that carry, {decoration} that do not, in {:.0} s",
            clock.elapsed().as_secs_f32()
        );
    }
}

/// What a script waits for before it plays a clip is read off its tree: the handler's event, the waits before the order, and
/// what the function that runs it waited for.
#[test]
fn the_gates_of_a_ride_are_read_from_the_script() {
    let (area, lift, me) = (
        EntityId::new(1, 0),
        EntityId::new(2, 0),
        EntityId::new(3, 0),
    );
    let vars: Vars = [
        ("Area".to_owned(), MacroValue::Entity(area)),
        ("Lift".to_owned(), MacroValue::Entity(lift)),
    ]
    .into_iter()
    .collect();
    let block = MacroBlock {
        id: 0,
        statements: vec![
            MacroStatement::Wait(BoolExpr::Event {
                kind: ss2_sim::wld_macro::EventKind::Single,
                events: vec![(ObjExpr::Var("Area".into()), "Activated".into())],
            }),
            MacroStatement::Wait(BoolExpr::Time(ObjExpr::Int(3))),
            MacroStatement::Action {
                object: ObjExpr::Var("Lift".into()),
                name: "PlayAnim".into(),
                args: vec![MacroVariant::Str("Up".into())],
                is_async: false,
            },
        ],
    };
    let mut walk = Walk {
        vars: &vars,
        this: me,
        function: "Main",
        is_mover: &|id| id == lift,
        out: Vec::new(),
        runs: Vec::new(),
    };
    walk.block(&block, &mut Vec::new());
    assert_eq!(walk.out.len(), 1);
    assert_eq!(walk.out[0].clip.as_deref(), Some("Up"));
    assert_eq!(
        walk.out[0].gates,
        vec![
            Gate::Events(vec![(area, "Activated".to_owned())]),
            Gate::Seconds(3.0)
        ]
    );
}
