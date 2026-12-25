//! Whole characters, one by one (roadmap T09-868): every character the campaign's levels place or
//! spawn is made on a flat, open floor opposite a player who stands, walks round it or hides, and
//! followed. What it does is told beside what its files say. It judges little: somebody reads it.
//! How to start it: `docs/SCENARIOS.md`. Needs the game data and does nothing unless asked; what it
//! prints is game content and stays out of the repository.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;

use ss2_core::math::{Quat, Vec3};
use ss2_format_cb::Medium;
use ss2_sim::wld_records::ParsedWld;
use ss2_sim::{EntityId, MemberKey, Record, RecordValue};
use ss2_vfs::Vfs;
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use crate::action_run::watch;
use crate::action_select::{ActionKind as Pick, MomentHandler};
use crate::ai::AiProfile;
use crate::behavior::CompiledBehavior;
use crate::difficulty::Difficulty;
use crate::enemy_attacks::AttackAction;
use crate::entities::{GameplayWorld, PuppetRuntime};
use crate::facing::{heading_of, wrap};
use crate::play::{PLAYER_TARGET, PlayInput, PlaySession};
use crate::projectile::{DamageHit, DamageTarget, DamageType};
use crate::senses::{Senses, Sensitivity};

const DT: f32 = 1.0 / 60.0;
/// The weapons the player shoots with.
const PISTOL: u16 = 12;
const ROCKETS: u16 = 6;

/// A character as the levels use it.
pub(crate) struct Kind {
    /// What it is called here: its files, its class and its riders.
    pub(crate) name: String,
    /// The level whose stage it is made on.
    pub(crate) level: String,
    pub(crate) record: Record,
    /// How it finds a foe, of all the records of this kind.
    senses: BTreeSet<String>,
    /// It is made in the air.
    pub(crate) flies: bool,
    /// How often the campaign's levels hold it.
    pub(crate) count: usize,
    pub(crate) levels: BTreeSet<String>,
}

pub(crate) fn file_name(path: &str) -> String {
    let file = path.rsplit(['/', '\\']).next().unwrap_or(path);
    file.trim_end_matches(".ep")
        .trim_end_matches(".cb")
        .to_owned()
}

pub(crate) fn text(record: &Record, name: &str) -> Option<String> {
    match record.find(&MemberKey::named("SPuppetEntity", name)) {
        Some(RecordValue::Text(s) | RecordValue::File(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

pub(crate) fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

pub(crate) fn number(name: &str, or: f32) -> f32 {
    env(name).and_then(|v| v.parse().ok()).unwrap_or(or)
}

/// What stands on the flat floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ground {
    Open,
    /// A wall across the middle.
    Wall,
    /// A tower with sheer sides in the middle.
    Tower,
}

/// How high the tower is.
const TOWER: f32 = 12.0;

/// The flat floor and what stands on it.
pub(crate) fn floor(ground: Ground) -> Arc<LevelScene> {
    let mut scene = LevelScene::test_room();
    let mut slab = scene.instances[0];
    slab.transform.translation = Vec3::new(0.0, -1.0, 0.0);
    slab.transform.scale = Vec3::new(1200.0, 2.0, 1200.0);
    let mut instances = vec![slab];
    let mut block = scene.instances[1];
    (block.transform.translation, block.transform.scale) = match ground {
        Ground::Tower => (Vec3::Y * (TOWER * 0.5), Vec3::new(5.0, TOWER, 5.0)),
        _ => (Vec3::new(0.0, 5.0, 4.0), Vec3::new(14.0, 10.0, 1.0)),
    };
    if ground != Ground::Open {
        instances.push(block);
    }
    scene.instances = instances;
    Arc::new(scene)
}

/// What the player does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Player {
    Still,
    Round,
    /// Behind a wall.
    Wall,
    /// On a tower nobody can climb.
    Tower,
    /// Dies after [`CHANGE`].
    Dies,
    /// Is far away after [`CHANGE`].
    Leaves,
    /// Shoots with a pistol, 10 of damage each 0.6 s, until it is dead (not each second: some heal that fast, and
    /// a rocket a second would meet each bullet).
    Shoots,
    /// The same with rockets.
    Rockets,
    /// Sets it on fire.
    Burns,
    /// Its riders are shot dead, or what they ride.
    KillsRiders,
    KillsMount,
}

/// When the player dies or leaves, or the riders or the mount die, seconds.
const CHANGE: f32 = 8.0;

/// What one character did.
#[derive(Default)]
struct Seen {
    name: String,
    noticed: Option<f32>,
    /// Action words: how often each started and was refused, and when each start was.
    started: BTreeMap<String, Vec<(f32, f32)>>,
    refused: BTreeMap<String, usize>,
    bands: BTreeMap<String, f32>,
    distance: Vec<f32>,
    /// Seconds with a walking clip and no way made; way made with a standing clip.
    on_the_spot: f32,
    sliding: f32,
    turns_back: usize,
    last_turn: f32,
    ways_back: usize,
    last_way: Vec3,
    height: (f32, f32),
    top_speed: f32,
    /// The greatest angle between its front and the player while it attacks.
    off_front: f32,
    clips: BTreeMap<String, f32>,
    idle_for: f32,
    longest_idle: f32,
    at: Option<Vec3>,
    yaw: Option<f32>,
    /// The attack begun last.
    attack: String,
    /// Seconds with the point others aim at out of its body, and how far out at most.
    off_body: (f32, f32),
    health: f32,
    /// How often it was hurt, by how much in all, and what it healed.
    hurt: (usize, f32, f32),
}

fn front(p: &PuppetRuntime) -> f32 {
    let (_, rotation, _) = p.model_transform.to_scale_rotation_translation();
    heading_of(rotation * Vec3::NEG_Z)
}

impl Seen {
    fn look(&mut self, t: f32, p: &PuppetRuntime, player: Vec3) {
        let at = p.position;
        let yaw = front(p);
        let to = player - at;
        let far = (to * Vec3::new(1.0, 0.0, 1.0)).length();
        self.distance.push(far);
        if self.noticed.is_none() && p.blackboard.foe.is_some() {
            self.noticed = Some(t);
        }
        if let Some(def) = p.brain.as_ref().map(|b| &b.def) {
            let state = def
                .states
                .get(usize::from(p.blackboard.state))
                .map_or("?", |s| s.name.as_str());
            let band = p
                .blackboard
                .band
                .and_then(|b| def.area_name(b))
                .unwrap_or("-");
            *self.bands.entry(format!("{state}/{band}")).or_default() += DT;
        }
        let out = p.nearest_part(p.shoot_target()).map_or(0.0, |(d, _)| d);
        if out > 0.1 {
            self.off_body = (self.off_body.0 + DT, self.off_body.1.max(out));
        }
        let change = p.health - self.health;
        if self.at.is_some() && change < 0.0 {
            self.hurt.0 += 1;
            self.hurt.1 -= change;
        } else if self.at.is_some() {
            self.hurt.2 += change;
        }
        self.health = p.health;
        let attacking = p.actions.is_attacking();
        if attacking {
            let off = wrap(heading_of(to) - yaw).abs().to_degrees();
            self.off_front = self.off_front.max(off);
        }
        let clip = p
            .actions
            .animation()
            .map(|c| format!("*{c}"))
            .or_else(|| p.locomotion.playing().map(|c| c.clip.clone()));
        if let Some(clip) = clip {
            *self.clips.entry(clip).or_default() += DT;
        }
        if let (Some(from), Some(before)) = (self.at, self.yaw) {
            let way = (at - from) * Vec3::new(1.0, 0.0, 1.0);
            let speed = way.length() / DT;
            self.top_speed = self.top_speed.max(speed);
            if !p.actions.is_busy() && !p.is_riding() {
                let class = p.locomotion.class();
                if class != crate::moving_anim::speed::IDLE && speed < 0.2 {
                    self.on_the_spot += DT;
                }
                if class == crate::moving_anim::speed::IDLE && speed > 1.0 {
                    self.sliding += DT;
                }
            }
            let turned = wrap(yaw - before);
            if turned.abs() > 0.005 {
                if self.last_turn * turned < 0.0 {
                    self.turns_back += 1;
                }
                self.last_turn = turned;
            }
            if speed > 0.5 {
                if self.last_way.dot(way) < 0.0 {
                    self.ways_back += 1;
                }
                self.last_way = way;
            }
            if speed < 0.1 && !p.actions.is_busy() {
                self.idle_for += DT;
                self.longest_idle = self.longest_idle.max(self.idle_for);
            } else {
                self.idle_for = 0.0;
            }
        }
        self.height = if self.distance.len() == 1 {
            (at.y, at.y)
        } else {
            (self.height.0.min(at.y), self.height.1.max(at.y))
        };
        self.at = Some(at);
        self.yaw = Some(yaw);
    }

    fn act(&mut self, t: f32, far: f32, word: &str, started: bool) {
        if started {
            if ["melee:", "shoot:", "leap:", "runover:"]
                .iter()
                .any(|a| word.starts_with(a))
            {
                self.attack = word.to_owned();
            }
            self.started
                .entry(word.to_owned())
                .or_default()
                .push((t, far));
        } else {
            *self.refused.entry(word.to_owned()).or_default() += 1;
        }
    }

    /// The middle of the distances of the last ten seconds.
    fn rest(&self) -> (f32, f32, f32) {
        let from = self.distance.len().saturating_sub(600);
        let mut last = self.distance[from..].to_vec();
        last.sort_by(f32::total_cmp);
        let at = |k: usize| last.get(k).copied().unwrap_or(f32::NAN);
        (at(0), at(last.len() / 2), at(last.len().saturating_sub(1)))
    }

    fn tell(&self) -> String {
        let mut out = String::new();
        let (near, mid, far) = self.rest();
        let noticed = self
            .noticed
            .map_or("NEVER NOTICED".to_owned(), |t| format!("noticed {t:.2}"));
        let _ = write!(
            out,
            "{} {noticed} rest {near:.1}/{mid:.1}/{far:.1} top {:.1} h {:.1}..{:.1} off {:.0} idle {:.1}",
            self.name,
            self.top_speed,
            self.height.0,
            self.height.1,
            self.off_front,
            self.longest_idle
        );
        for (what, seconds) in [("SPOT", self.on_the_spot), ("SLIDE", self.sliding)] {
            if seconds > 0.7 {
                let _ = write!(out, " {what} {seconds:.1}");
            }
        }
        for (what, n) in [("TURNS", self.turns_back), ("WAYS", self.ways_back)] {
            if n > 40 {
                let _ = write!(out, " {what} {n}");
            }
        }
        if self.off_body.0 > 0.0 {
            let _ = write!(
                out,
                " AIM POINT OFF BODY {:.1} s by {:.1} m",
                self.off_body.0, self.off_body.1
            );
        }
        if self.hurt != (0, 0.0, 0.0) {
            let (times, by, healed) = self.hurt;
            let _ = write!(out, " hurt x{times} by {by:.0} healed {healed:.0}");
        }
        for (word, times) in &self.started {
            let gaps: Vec<f32> = times.windows(2).map(|w| w[1].0 - w[0].0).collect();
            let gap = gaps.iter().sum::<f32>() / gaps.len().max(1) as f32;
            let near = times.iter().map(|t| t.1).fold(f32::INFINITY, f32::min);
            let far = times.iter().map(|t| t.1).fold(0.0, f32::max);
            let _ = write!(
                out,
                "\n      {word} x{} first {:.1} every {gap:.1} from {near:.1}..{far:.1} m",
                times.len(),
                times[0].0
            );
        }
        if !self.refused.is_empty() {
            let _ = write!(out, "\n      REFUSED {:?}", self.refused);
        }
        let line = |of: &BTreeMap<String, f32>| {
            let mut all: Vec<_> = of.iter().collect();
            all.sort_by(|a, b| b.1.total_cmp(a.1));
            all.iter()
                .take(9)
                .map(|(k, v)| format!("{k} {v:.1}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = write!(out, "\n      bands {}", line(&self.bands));
        let _ = write!(out, "\n      clips {}", line(&self.clips));
        out
    }
}

fn lists(def: &CompiledBehavior, handler: &MomentHandler<AttackAction>) -> String {
    let mut out = String::new();
    for list in &handler.lists {
        let words: Vec<String> = list
            .actions
            .iter()
            .map(|a| {
                let word = match &a.kind {
                    Pick::Act(AttackAction::Behavior(i)) => deep(def, *i),
                    Pick::PassOn => "pass".into(),
                    Pick::NoAction => "nothing".into(),
                    other => format!("{other:?}"),
                };
                let term = a
                    .term
                    .as_ref()
                    .map_or(String::new(), |t| format!(" if {t:?}"));
                format!("{word}*{}{term}", a.weight)
            })
            .collect();
        let _ = write!(out, " {:?}[{}]", list.moment, words.join("; "));
    }
    out
}

fn deep(def: &CompiledBehavior, index: u32) -> String {
    let word = def.action(index).map_or("?".into(), |k| {
        use ss2_format_cb::ActionKind as A;
        match k {
            A::Shoot(_) | A::LocalMove(_) | A::Wait { .. } | A::Emotion { .. } => {
                format!("{k:?}")
            }
            _ => watch::word(k),
        }
    });
    match def.list(index) {
        Some(list) => {
            let inner: Vec<String> = list.iter().map(|e| deep(def, e.action)).collect();
            format!("{word}({})", inner.join(" + "))
        }
        None => word,
    }
}

/// How well somebody with these senses finds a foe, and may go after him.
pub(crate) fn keen(senses: &Senses) -> (i32, bool) {
    let sight = match senses.sensitivity {
        Sensitivity::DeadHorse => 0,
        Sensitivity::DamageOnly => 1,
        Sensitivity::DamageAndSense => 2,
        Sensitivity::ShortSighted => 3,
        Sensitivity::Standard => 7,
        Sensitivity::LongSighted => 6,
        Sensitivity::HearThroughWalls => 5,
        Sensitivity::SeeThroughWalls => 4,
    };
    (sight, senses.allowed_moving_range < 0.0)
}

/// What the files of `p` say.
fn tell_files(vfs: &dyn Vfs, world: &GameplayWorld, p: &PuppetRuntime) {
    eprintln!("  {:?} {:?}", p.params_path, p.alignment);
    // T09-871: whether its hit volumes can follow its upper body.
    if let Some((hulls, on_spine, sideways, upwards)) = world.spine_hulls(p) {
        eprintln!(
            "  HULLS {hulls} parts with hulls, {on_spine} on the spine; bones move hulls {}; a hull moves up to {sideways:.2} m with the upper body turned to its side limit, {upwards:.2} m up to its upward limit",
            p.body.is_some_and(|b| b.bones_move_hulls)
        );
    }
    let Some(brain) = &p.brain else {
        let why = p.behavior_path.as_deref().map(|path| {
            crate::behavior::load(vfs, path)
                .map(|_| "it reads")
                .map_err(|e| e.clone())
        });
        eprintln!("  FILES no behaviour: {why:?}");
        return;
    };
    let def = &brain.def;
    if let Some(look) = p
        .params_path
        .as_deref()
        .and_then(|path| crate::spine_look::LookParams::read(vfs, path))
    {
        eprintln!(
            "  LOOKS {:.0} {:.0} degrees about at {:.0} a second; {:?}",
            look.limits.max_heading.to_degrees(),
            look.limits.max_pitch.to_degrees(),
            look.limits.speed.to_degrees(),
            p.motion.map(|m| m.abilities)
        );
    }
    eprintln!(
        "  FILES {} active {} sense {} threat {} react {} health {} score {} turn {:?} speed {:?} stretch {} ko {:?} death {:?} senses {:?}",
        def.name,
        def.active_range,
        def.sense_range,
        def.threat_range,
        def.initial_reaction_period,
        p.max_health,
        p.kill_score,
        p.turn_rate,
        p.attack.as_ref().map(|a| a.chase_speed),
        p.stretch,
        p.attack.as_ref().and_then(|a| a.knockout),
        p.death,
        p.senses,
    );
    let all = lists(def, &def.handler);
    if !all.is_empty() {
        eprintln!("    always:{all}");
    }
    if let Some(own) = def.instance() {
        eprintln!("    own:{}", lists(def, own));
    }
    for state in &def.states {
        eprintln!("    state {}:{}", state.name, lists(def, &state.handler));
        for medium in [Medium::Land, Medium::Air, Medium::Water] {
            for band in state.bands(medium) {
                eprintln!(
                    "      {medium:?} {} < {} m, {:?} x{:.2} look {} think {:?}:{}",
                    band.name,
                    band.distance,
                    band.mover_kind(0.5),
                    band.speed_factor(),
                    band.look_at_foe(),
                    band.timing,
                    lists(def, &band.handler)
                );
            }
        }
    }
    let tables = &brain.attacks;
    let events = |animation: &str| -> String {
        let Some(table) = p.actions.clip_table() else {
            return "no clips".to_owned();
        };
        let told = |a: &crate::model_clips::ClipAlternative| {
            let at: Vec<String> = a
                .blasts
                .iter()
                .map(|e| {
                    let places: Vec<String> = e
                        .places
                        .iter()
                        .map(|(name, at)| format!("{name} {:.1}", at.position))
                        .collect();
                    format!("{:?} {} at {:.2} {places:?}", e.kind, e.id, e.seconds)
                })
                .collect();
            format!("{} {:?} s: {}", a.clip, a.seconds, at.join(", "))
        };
        table.alternatives(animation).map_or_else(
            || format!("no {animation}"),
            |all| all.iter().map(told).collect::<Vec<_>>().join(" / "),
        )
    };
    for (id, swing) in &tables.swings {
        eprintln!("    clip of {id}: {}", events(&swing.animation));
        let blows: Vec<String> = swing
            .blasts
            .iter()
            .map(|b| {
                format!(
                    "{} {} r{} kick {} from {}",
                    b.id, b.damage, b.radius, b.kick_impulse, b.attachment
                )
            })
            .collect();
        eprintln!("    melee {id}: {} [{}]", swing.animation, blows.join(", "));
    }
    for (id, s) in &tables.series {
        let blasts: Vec<String> = s
            .blasts
            .iter()
            .map(|b| {
                let shot = b.projectile.as_ref().map(|c| {
                    format!(
                        "speed {} damage {:?}+{:?} r{:?}..{:?} life {} on its owner x{} and x{}",
                        c.flying_speed,
                        c.direct_damage,
                        c.area_damage,
                        c.damage_hotspot,
                        c.damage_falloff,
                        c.life_time,
                        c.direct_damage_owner_multiplier,
                        c.range_damage_owner_multiplier
                    )
                });
                format!("{} {:?} {:?} {:?}", b.id, shot, b.bullets, b.aim)
            })
            .collect();
        eprintln!(
            "    shoot {id}: start {} max {} stop {} before {} aim {}:{} after {} prepare {} clips {:?} reload {} mover {:?} [{}]",
            s.start_distance,
            s.max_wait,
            s.must_stop,
            s.wait_before,
            s.aim_animation,
            s.aim_time,
            s.wait_after,
            s.prepare,
            s.animations
                .iter()
                .map(|a| format!(
                    "{}@{}{}",
                    a.id,
                    a.period,
                    if a.looping { " loop" } else { "" }
                ))
                .collect::<Vec<_>>(),
            s.reload,
            s.forced_mover,
            blasts.join(", ")
        );
    }
    for (id, leap) in &tables.leaps {
        eprintln!("    leap {id}: {leap:?}");
    }
    for (id, over) in &tables.run_overs {
        eprintln!("    runover {id}: {over:?}");
    }
}

/// One stage: a level's characters, their files read.
pub(crate) fn stage(vfs: &dyn Vfs, bytes: &[u8]) -> (GameplayWorld, Vec<Record>) {
    let wld = ParsedWld::parse(bytes).expect("a world");
    let (mut world, records) = GameplayWorld::stage(&wld);
    world.resolve_enemy_attacks(vfs, &AiProfile::default());
    world.resolve_kill_scores(vfs);
    world.resolve_spawn_effects(vfs);
    world.clear_stage();
    (world, records)
}

/// A session on `ground` with nobody on it but the player, `far` in front of the middle.
pub(crate) fn session(
    ground: &Arc<LevelScene>,
    world: &GameplayWorld,
    difficulty: Difficulty,
    far: f32,
) -> PlaySession {
    let mut s = PlaySession::new(ground.clone(), build_static(ground).expect("a floor"));
    *s.gameplay_mut() = world.clone();
    let gravity = ground.gravity;
    s.gameplay_mut().set_gravity(gravity);
    s.gameplay_mut().player_born();
    s.set_difficulty(difficulty);
    s.teleport(Vec3::new(0.0, 0.0, far));
    s.look_at(Vec3::new(0.0, 1.5, 0.0));
    s
}

/// Damage enough to kill `id` at once, as a bullet.
fn kill(s: &mut PlaySession, id: EntityId) {
    let Some(target) = s.gameplay().puppet(id).map(DamageTarget::target_id) else {
        return;
    };
    for body in s.gameplay_mut().damage_targets_mut() {
        if body.target_id() == target {
            let point = body.position();
            body.receive_damage(DamageHit {
                impulse: None,
                amount: 100_000.0,
                damage_type: DamageType::Piercing,
                dealer: PLAYER_TARGET,
                direction: Vec3::NEG_Z,
                point,
            });
        }
    }
}

/// Follow `kind` for `seconds` and tell what it and its riders did.
#[allow(clippy::too_many_lines)]
fn fight(
    vfs: &dyn Vfs,
    ground: &Arc<LevelScene>,
    world: &GameplayWorld,
    kind: &Kind,
    far: f32,
    player: Player,
    seconds: f32,
) {
    let mut s = session(ground, world, Difficulty::Normal, far);
    // Every how many ticks it says where each is, if at all.
    let every = number("SS2_FIGHTS_TRACE", 0.0) as usize;
    let trace = every > 0;
    // It looks at the player: turned half round from the model's own front.
    let turned = Quat::from_rotation_y(std::f32::consts::PI);
    let mut start = Vec3::new(0.0, 0.05, if player == Player::Wall { -6.0 } else { 0.0 });
    if kind.flies {
        start.y = 10.0;
    }
    if player == Player::Tower {
        s.teleport(Vec3::Y * (TOWER + 0.05));
        start.z = -far;
    }
    let Some(main) = s.gameplay_mut().stage_one(&kind.record, start, turned) else {
        eprintln!("  NOT MADE");
        return;
    };
    s.set_respawn_on_fire(true);
    let mut seen: BTreeMap<EntityId, Seen> = BTreeMap::new();
    let (mut hits, mut shots, mut last_shots) = (Vec::new(), 0usize, BTreeSet::new());
    let (mut pushed, mut sounds) = (0.0f32, BTreeMap::<String, usize>::new());
    let mut effects = BTreeMap::<String, usize>::new();
    let (mut fired, mut died, mut gone) = (0, None, None);
    let mut last: BTreeMap<EntityId, String> = BTreeMap::new();
    let mut by: BTreeMap<String, (usize, f32)> = BTreeMap::new();
    let score = s.game_mode().score();
    let mut aimed: BTreeMap<String, (usize, usize, Vec<watch::Shot>)> = BTreeMap::new();
    let mut flown = BTreeMap::new();
    let _ = watch::take();
    let ticks = (seconds / DT) as usize;
    for tick in 0..ticks {
        let t = tick as f32 * DT;
        let changed = tick == (CHANGE / DT) as usize;
        if player != Player::Dies || t < CHANGE {
            s.set_vitals(100.0, 0.0);
        } else if changed {
            s.set_vitals(0.0, 0.0);
        }
        if changed && player == Player::Leaves {
            s.teleport(Vec3::new(0.0, 0.0, 550.0));
        }
        let enemy = s.gameplay().puppet(main).map(|p| p.position);
        if changed && player == Player::KillsMount {
            kill(&mut s, main);
        }
        if changed && player == Player::KillsRiders {
            for rider in s.gameplay().riders_of(main) {
                kill(&mut s, rider);
            }
        }
        if player == Player::Burns && tick == 120 {
            s.ignite_puppet(main);
        }
        let weapon = match player {
            Player::Shoots => Some(PISTOL),
            Player::Rockets => Some(ROCKETS),
            _ => None,
        };
        if let Some(weapon) = weapon
            && tick >= 60
            && tick % 37 == 0
            && let Some(at) = s.gameplay().puppet(main).map(PuppetRuntime::shoot_target)
        {
            s.look_at(at);
            let shot = s.fire_weapon_shot(weapon, 1.0, 1, false, vfs, &mut []);
            fired += 1;
            shot.expect("the weapon shoots");
        }
        let mut input = PlayInput::default();
        if player == Player::Round {
            if let Some(at) = enemy {
                s.look_at(at + Vec3::Y * 1.5);
            }
            input.movement = Vec3::new(1.0, 0.0, 0.0);
        }
        let feet = s.feet();
        s.update(&input, DT);
        let after = s.feet();
        if player != Player::Round {
            pushed = pushed.max((after - feet).length() / DT);
        }
        for hit in s.take_player_hits() {
            hits.push((t, hit.amount));
            let attack = seen
                .values()
                .map(|one| one.attack.as_str())
                .find(|a| !a.is_empty())
                .unwrap_or("nothing");
            let entry = by.entry(attack.to_owned()).or_default();
            *entry = (entry.0 + 1, entry.1 + hit.amount);
        }
        for one in s.projectiles().views() {
            let near = flown.entry(one.id).or_insert((f32::MAX, Vec3::ZERO));
            let to = one.position - (after + Vec3::Y);
            if to.length() < near.0 {
                (near.0, near.1) = (to.length(), to);
            }
            if trace {
                eprintln!(
                    "    {t:.2} shot {:?} at {:.1} flies {:.1}, {:.1} off him",
                    one.id,
                    one.position,
                    one.velocity,
                    to.length()
                );
            }
        }
        let now: BTreeSet<_> = s.projectiles().views().map(|p| p.id).collect();
        shots += now.difference(&last_shots).count();
        last_shots = now;
        for sound in s.gameplay_mut().take_world_sounds() {
            let all = format!("{sound:?}");
            let end = all.find([' ', '(', '{']).unwrap_or(all.len());
            *sounds.entry(all[..end].to_owned()).or_default() += 1;
        }
        for sound in s.gameplay_mut().drain_sound_requests() {
            *sounds.entry(sound.scheme_id).or_default() += 1;
        }
        for effect in s.take_combat_fx() {
            let all = format!("{effect:?}");
            let end = all.find([' ', '(', '{']).unwrap_or(all.len());
            *effects.entry(all[..end].to_owned()).or_default() += 1;
        }
        if died.is_none() && s.gameplay().puppet(main).is_none() {
            died = Some(t);
            let bodies: Vec<String> = s
                .gameplay()
                .corpses()
                .map(|c| format!("body {:?} for {:.1} s", c.clip, c.remaining()))
                .collect();
            eprintln!(
                "    DIED at {t:.2} after {fired} shots: {bodies:?} score {} effects {effects:?} sounds {sounds:?}",
                s.game_mode().score() - score
            );
        }
        if died.is_some() && gone.is_none() && s.gameplay().corpses().next().is_none() {
            gone = Some(t);
        }
        for shot in watch::take_shots() {
            if trace {
                eprintln!("    {t:.2} {shot:.0?}");
            }
            let attack = seen
                .values()
                .map(|one| one.attack.as_str())
                .find(|a| !a.is_empty())
                .unwrap_or("nothing");
            let entry = aimed.entry(attack.to_owned()).or_default();
            entry.0 += 1;
            entry.1 += usize::from(shot.off.is_none_or(|off| off > 8.0));
            entry.2.push(shot);
        }
        let acts = watch::take();
        for p in s.gameplay().alive_puppets() {
            let entry = seen.entry(p.entity).or_insert_with(|| Seen {
                name: file_name(p.params_path.as_deref().unwrap_or("?")),
                ..Seen::default()
            });
            entry.look(t, p, after);
            // Each change of what it is seen to do.
            if trace {
                let clip = p.actions.animation().map(str::to_owned).unwrap_or_else(|| {
                    let playing = p.locomotion.playing();
                    playing.map_or_else(String::new, |c| c.clip.clone())
                });
                let shows = format!("{clip} {:?} {:?}", p.anim, p.ko);
                let before = last.insert(p.entity, shows.clone());
                if before.as_deref().and_then(|b| b.split(' ').next()) != Some(&clip) {
                    eprintln!("    {t:.2} {} shows {shows}", entry.name);
                }
            }
        }
        // Whose action it was is not told by the log: the one with that action in its file.
        for (word, started) in acts {
            let owner = s.gameplay().alive_puppets().find(|p| {
                p.brain.as_ref().is_some_and(|b| {
                    (0..b.def.action_count() as u32)
                        .any(|i| b.def.action(i).is_some_and(|k| watch::word(k) == word))
                })
            });
            if let Some(p) = owner {
                let far = ((after - p.position) * Vec3::new(1.0, 0.0, 1.0)).length();
                if let Some(entry) = seen.get_mut(&p.entity) {
                    entry.act(t, far, &word, started);
                }
                if trace {
                    eprintln!("    {t:.2} {word} {started} at {far:.1} m");
                }
            }
        }
        if trace && tick % every == 0 {
            for p in s.gameplay().alive_puppets() {
                let to = after - p.position;
                eprintln!(
                    "    {t:.2} {} {:.0} at {:.1} yaw {:.0} (player {:.0}) v {:.1} {:?} band {:?} {:?} clip {:?}/{:?}",
                    file_name(p.params_path.as_deref().unwrap_or("?")),
                    p.health,
                    p.position,
                    front(p).to_degrees(),
                    heading_of(to).to_degrees(),
                    p.velocity.length(),
                    p.ai.phase,
                    p.blackboard.band.map(|b| b.raw()),
                    p.blackboard.mover,
                    p.actions.animation(),
                    p.locomotion.playing().map(|c| &c.clip),
                );
            }
        }
    }
    let total: f32 = hits.iter().map(|h| h.1).sum();
    let mut sizes: BTreeMap<String, usize> = BTreeMap::new();
    for h in &hits {
        *sizes.entry(format!("{:.1}", h.1)).or_default() += 1;
    }
    eprintln!(
        "  FIGHT {far} m {player:?}: hits {} total {total:.0} first {:.1} sizes {sizes:?} by {by:?}; died {died:?} gone {gone:?}; shots {shots}; pushed {pushed:.1}; sounds {sounds:?}; effects {effects:?}",
        hits.len(),
        hits.first().map_or(f32::NAN, |h| h.0)
    );
    if !flown.is_empty() {
        let passed: Vec<String> = flown
            .values()
            .take(12)
            .map(|(near, to)| format!("{near:.1} ({:.0} up)", to.y))
            .collect();
        eprintln!("    PASSED {passed:?}");
    }
    for (attack, (all, wide, list)) in &aimed {
        let span = |of: &dyn Fn(&watch::Shot) -> Option<f32>| {
            let some = list.iter().filter_map(of);
            let low = some.clone().fold(f32::INFINITY, f32::min);
            format!("{low:.0}..{:.0}", some.fold(f32::NEG_INFINITY, f32::max))
        };
        eprintln!(
            "    SHOTS {attack}: {all}, wide {wide}; foe {} {} barrel {} {} window {:?}",
            span(&|s| Some(s.foe.0)),
            span(&|s| Some(s.foe.1)),
            span(&|s| s.barrel.map(|b| b.0)),
            span(&|s| s.barrel.map(|b| b.1)),
            list[0].window
        );
    }
    for one in seen.values() {
        eprintln!("    {}", one.tell());
    }
}

/// Every character the 42 campaign levels place or spawn, by what makes it different (its files,
/// class, start state, riders), and the bytes of each level.
pub(crate) fn campaign_kinds(vfs: &dyn Vfs) -> (BTreeMap<String, Kind>, BTreeMap<String, Vec<u8>>) {
    let mut kinds: BTreeMap<String, Kind> = BTreeMap::new();
    let mut bytes_of: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for level in ss2_vfs::levels::discover_levels(vfs).expect("levels") {
        if !level.id.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let bytes = vfs.read(&level.wld).expect("the level reads").to_vec();
        let wld = ParsedWld::parse(&bytes).expect("a world");
        let (world, records) = GameplayWorld::stage(&wld);
        for record in records {
            let Some(params) = text(&record, "en_pppPuppetParams") else {
                continue;
            };
            let behavior = text(&record, "en_pcbCharacterBehavior");
            let mut name = format!(
                "{}|{}",
                file_name(&params),
                behavior.as_deref().map_or("-".into(), file_name)
            );
            if record.class != "SLeggedCharacterEntity" {
                let _ = write!(name, "|{}", record.class);
            }
            // A state of its own to start in, and moments of its own.
            if let Some(state) = text(&record, "en_idDefaultState") {
                let _ = write!(name, "#{state}");
            }
            if record.members.iter().any(|m| {
                m.name.ends_with("_hmhMomentHandler")
                    && matches!(m.value, RecordValue::Ref(Some(_)))
            }) {
                name.push('!');
            }
            for (rider, brain, seat) in world.placed_riders(&record) {
                let brain = brain.as_deref().map_or("-".into(), file_name);
                let _ = write!(name, "+{}|{brain}@{seat}", file_name(&rider));
            }
            let senses = Senses::from_record(&record);
            let kind = kinds.entry(name.clone()).or_insert_with(|| Kind {
                name,
                level: level.id.clone(),
                record: record.clone(),
                senses: BTreeSet::new(),
                flies: false,
                count: 0,
                levels: BTreeSet::new(),
            });
            // The one that finds a foe best stands for all.
            if keen(&senses) > keen(&Senses::from_record(&kind.record)) {
                (kind.record, kind.level) = (record, level.id.clone());
            }
            kind.senses.insert(format!(
                "{:?} short {} sense {} moves {}{}",
                senses.sensitivity,
                senses.short_sight_distance,
                senses.sense_range,
                senses.allowed_moving_range,
                if senses.sound_check_disabled {
                    " deaf"
                } else {
                    ""
                }
            ));
            kind.count += 1;
            kind.levels.insert(level.id.clone());
        }
        bytes_of.insert(level.id.clone(), bytes);
    }
    (kinds, bytes_of)
}

/// `SS2_FIGHTS` names characters (parts of their names, commas) or `all`; `SS2_FIGHTS_PART=i/n`
/// takes every n-th; `SS2_FIGHTS_ONLY=list` tells only who there is, `files` what their files say,
/// `fights` and `ends` are the two halves of what they are put through;
/// `SS2_FIGHTS_SECONDS`, `SS2_FIGHTS_METRES` (commas) and `SS2_FIGHTS_TRACE` say how each is
/// followed.
#[test]
fn every_enemy_fights() {
    let Ok(dir) = ss2_testkit::game_data_dir() else {
        eprintln!("skipped: no game data");
        return;
    };
    let Some(asked) = env("SS2_FIGHTS") else {
        eprintln!("skipped: SS2_FIGHTS is not set");
        return;
    };
    let only = env("SS2_FIGHTS_ONLY").unwrap_or_default();
    let vfs = ss2_vfs::mount_install(&dir).expect("the install mounts");
    let (kinds, bytes_of) = campaign_kinds(&vfs);
    let mut chosen: Vec<Kind> = kinds
        .into_values()
        .filter(|k| asked == "all" || asked.split(',').any(|a| k.name.contains(a)))
        .collect();
    if let Some(part) = env("SS2_FIGHTS_PART")
        && let Some((i, n)) = part.split_once('/')
        && let (Ok(i), Ok(n)) = (i.parse::<usize>(), n.parse::<usize>())
    {
        chosen = chosen.into_iter().skip(i).step_by(n.max(1)).collect();
    }
    // The characters of one stage together: its files are read once.
    chosen.sort_by(|a, b| (&a.level, &a.name).cmp(&(&b.level, &b.name)));
    let seconds = number("SS2_FIGHTS_SECONDS", 30.0);
    let metres: Vec<f32> = env("SS2_FIGHTS_METRES")
        .unwrap_or_else(|| "6,20,45".into())
        .split(',')
        .filter_map(|m| m.parse().ok())
        .collect();
    let (open, walled) = (floor(Ground::Open), floor(Ground::Wall));
    let tower = floor(Ground::Tower);
    let mut standing: Option<(String, GameplayWorld)> = None;
    for kind in &mut chosen {
        eprintln!(
            "KIND {} x{} in {:?} senses {:?}",
            kind.name, kind.count, kind.levels, kind.senses
        );
        if only == "list" {
            continue;
        }
        if standing.as_ref().is_none_or(|(l, _)| *l != kind.level) {
            let (world, _) = stage(&vfs, &bytes_of[&kind.level]);
            standing = Some((kind.level.clone(), world));
        }
        let world = &standing.as_ref().expect("just set").1;
        {
            let mut s = session(&open, world, Difficulty::Normal, 500.0);
            let one = s
                .gameplay_mut()
                .stage_one(&kind.record, Vec3::Y * 0.05, Quat::IDENTITY);
            s.update(&PlayInput::default(), DT);
            for p in s.gameplay().alive_puppets() {
                if Some(p.entity) == one {
                    // The worm "flies" through the ground.
                    kind.flies = p.medium() == Medium::Air && !kind.name.starts_with("Worm");
                } else {
                    eprintln!("  WITH {:?} {:?}", p.params_path, p.behavior_path);
                }
                tell_files(&vfs, s.gameplay(), p);
            }
        }
        if only == "files" {
            continue;
        }
        let kind = &*kind;
        let wanted = |what: &str| only.is_empty() || only.split(',').any(|o| o == what);
        if wanted("fights") {
            for &far in &metres {
                for player in [Player::Still, Player::Round] {
                    fight(&vfs, &open, world, kind, far, player, seconds);
                }
            }
            fight(&vfs, &walled, world, kind, 8.0, Player::Wall, seconds);
            fight(&vfs, &tower, world, kind, 25.0, Player::Tower, seconds);
        }
        if wanted("ends") {
            for player in [Player::Dies, Player::Leaves] {
                fight(&vfs, &open, world, kind, 20.0, player, 16.0);
            }
            for player in [Player::Shoots, Player::Rockets, Player::Burns] {
                fight(&vfs, &open, world, kind, 20.0, player, seconds);
            }
            if !world.placed_riders(&kind.record).is_empty() {
                for player in [Player::KillsRiders, Player::KillsMount] {
                    fight(&vfs, &open, world, kind, 20.0, player, 20.0);
                }
            }
        }
    }
}
