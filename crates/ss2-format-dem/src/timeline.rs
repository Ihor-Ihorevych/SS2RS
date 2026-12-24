//! An entity timeline built from a demo: when each entity appeared and was deleted, its class
//! and, for puppets, parameter file, death time and position track (spec section 7).

use std::collections::BTreeMap;

use crate::bits::{Kind, Value, decode_members};
use crate::calls::{self, RemoteCall};
use crate::classes::{self, PLAYER_PUPPET};
use crate::game_info::{GAME_INFO, GameInfo};
use crate::members::{self, Thing};
use crate::puppet::PuppetState;
use crate::{Demo, Message, seconds_between};

/// What kind of puppet an entity is, from its class and parameter file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    /// The player puppet.
    Player,
    /// A puppet whose parameter file is under `Puppets/Enemies/`, `Puppets/Turrets/`,
    /// `Puppets/Bosses/` or `Puppets/Vehicles/` (vehicles in these levels are enemy craft).
    Enemy,
    /// A puppet whose parameter file is under `Puppets/NPCs/` (civilians, friendly characters).
    Npc,
    /// A puppet whose parameter file is not known (yet) or is elsewhere.
    OtherPuppet,
    /// Not a puppet.
    Other,
}

/// One entity's life in the stream. A handle the server reuses after a delete starts a new record.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityRecord {
    /// The server handle.
    pub handle: u32,
    /// The class code from the create message (`None` for a static level entity, which arrives by
    /// an initial update).
    pub class_code: Option<u32>,
    /// The entity's id in the level file (from the create message or the remap list).
    pub level_id: Option<u32>,
    /// Time of the create or initial update.
    pub created_at: i64,
    /// `true` when it arrived in the join snapshot (the first block).
    pub in_snapshot: bool,
    /// Time of the delete message, if any.
    pub deleted_at: Option<i64>,
    /// The body model of an item made at run time (a `.mdl` path).
    pub model: Option<String>,
    /// The parameter file path (puppets and projectiles).
    pub params: Option<String>,
    /// Time the alive flag went false or the health reached 0 (puppets).
    pub died_at: Option<i64>,
    /// Lowest health seen (puppets).
    pub min_health: Option<i32>,
    /// The puppet state as last sent.
    pub state: PuppetState,
    /// Position samples `(time, [x, y, z])`, one per message that moved the entity (puppets,
    /// projectiles, items, debris and props).
    pub track: Vec<(i64, [f32; 3])>,
    /// Heading samples `(time, radians)`, one per message that turned the puppet (T11-019).
    pub heading_track: Vec<(i64, f32)>,
    /// Health samples `(time, health)`, one per message that changed it (T11-019).
    pub health_track: Vec<(i64, i32)>,
    /// Armour samples `(time, armour)`, one per message that changed it (T11-019).
    pub armor_track: Vec<(i64, i32)>,
    /// Number of create/update bodies the class's member table could not read to the end;
    /// informative only.
    pub partial_bodies: u32,
    /// The player's view pitch samples `(time, radians)`, positive looking up (from the brain that
    /// drives the player).
    pub pitch_track: Vec<(i64, f32)>,
    /// What the player holds in either hand: `(time, hand, tool file)`; `None` when the hand holds
    /// no tool the stream has named. `hand` is the member (0 the first), which is not the same side
    /// in every demo: the file's `_R` or `_L` says the side.
    pub tool_track: Vec<(i64, u8, Option<String>)>,
    /// The position members of a thing as last sent (projectiles, items, debris, props).
    placed: [Option<f32>; 3],
}

impl EntityRecord {
    fn new(handle: u32, class_code: Option<u32>, level_id: Option<u32>, created_at: i64) -> Self {
        EntityRecord {
            handle,
            class_code,
            level_id,
            created_at,
            in_snapshot: false,
            deleted_at: None,
            model: None,
            params: None,
            died_at: None,
            min_health: None,
            state: PuppetState::default(),
            track: Vec::new(),
            heading_track: Vec::new(),
            health_track: Vec::new(),
            armor_track: Vec::new(),
            partial_bodies: 0,
            pitch_track: Vec::new(),
            tool_track: Vec::new(),
            placed: [None; 3],
        }
    }

    /// What kind of thing this is, when it is not a puppet.
    pub fn thing(&self) -> Option<Thing> {
        self.class_code.and_then(Thing::of)
    }

    /// The last known view pitch at or before `t` (the player).
    pub fn pitch_at(&self, t: i64) -> Option<f32> {
        let i = self.pitch_track.partition_point(|(s, _)| *s <= t);
        i.checked_sub(1).map(|i| self.pitch_track[i].1)
    }

    /// The tool file of member `hand` (0 or 1) at `t` (the player).
    pub fn tool_at(&self, hand: u8, t: i64) -> Option<&str> {
        let i = self.tool_track.partition_point(|(s, _, _)| *s <= t);
        self.tool_track[..i]
            .iter()
            .rev()
            .find(|(_, h, _)| *h == hand)
            .and_then(|(_, _, f)| f.as_deref())
    }

    /// The entity's role.
    pub fn role(&self) -> Role {
        let Some(code) = self.class_code else {
            return Role::Other;
        };
        if code == PLAYER_PUPPET {
            return Role::Player;
        }
        if !classes::is_puppet(code) {
            return Role::Other;
        }
        match self.params.as_deref() {
            Some(p)
                if ["/Enemies/", "/Turrets/", "/Bosses/", "/Vehicles/"]
                    .iter()
                    .any(|k| p.contains(k)) =>
            {
                Role::Enemy
            }
            Some(p) if p.contains("/NPCs/") => Role::Npc,
            _ => Role::OtherPuppet,
        }
    }

    /// True when the entity exists and is alive at `t` (created, not deleted, not dead).
    pub fn alive_at(&self, t: i64) -> bool {
        self.created_at <= t
            && self.deleted_at.is_none_or(|d| d > t)
            && self.died_at.is_none_or(|d| d > t)
    }

    /// True when the entity exists at `t` (dead bodies included).
    pub fn exists_at(&self, t: i64) -> bool {
        self.created_at <= t && self.deleted_at.is_none_or(|d| d > t)
    }

    /// The last known position at or before `t`.
    pub fn position_at(&self, t: i64) -> Option<[f32; 3]> {
        let i = self.track.partition_point(|(s, _)| *s <= t);
        i.checked_sub(1).map(|i| self.track[i].1)
    }

    /// The last known heading (radians) at or before `t`.
    pub fn heading_at(&self, t: i64) -> Option<f32> {
        let i = self.heading_track.partition_point(|(s, _)| *s <= t);
        i.checked_sub(1).map(|i| self.heading_track[i].1)
    }

    /// The last known health at or before `t`.
    pub fn health_at(&self, t: i64) -> Option<i32> {
        let i = self.health_track.partition_point(|(s, _)| *s <= t);
        i.checked_sub(1).map(|i| self.health_track[i].1)
    }

    /// The last known armour at or before `t`.
    pub fn armor_at(&self, t: i64) -> Option<i32> {
        let i = self.armor_track.partition_point(|(s, _)| *s <= t);
        i.checked_sub(1).map(|i| self.armor_track[i].1)
    }

    /// The short name of the parameter file (`BullSoldier` for `…/BullSoldier.ep`).
    pub fn params_name(&self) -> Option<&str> {
        let p = self.params.as_deref()?;
        let file = p.rsplit('/').next().unwrap_or(p);
        Some(file.strip_suffix(".ep").unwrap_or(file))
    }
}

/// The player brain's class code.
/// The current chapter's place among the player members, counted from the end: the members after
/// it are the same in both player tables.
const CHAPTER_FROM_END: usize = 20;

/// The server handle of the chapter a player puppet's body names.
pub(crate) fn chapter_handle(body: &[u8], kinds: &[Kind]) -> Option<u32> {
    let member = u8::try_from(kinds.len().checked_sub(CHAPTER_FROM_END)?).ok()?;
    decode_members(body, kinds)
        .get(member)
        .and_then(Value::as_u32)
}

const BRAIN: u32 = 0x11000;
/// The brain's members: the puppet it drives, and the pitch of its look direction.
const BRAIN_PUPPET: u8 = 0;
const BRAIN_PITCH: u8 = 7;
/// The player puppet's wanted tool of each hand (string table indices).
const TOOL_RIGHT: u8 = 63;
const TOOL_LEFT: u8 = 66;
/// A projectile's parameter file.
const PROJECTILE_PARAMS: u8 = 3;
/// An item's body model.
const ITEM_BODY: u8 = 20;

/// One brain: the puppet it drives and its pitch samples.
#[derive(Default)]
struct Brain {
    puppet: Option<u32>,
    pitch: Vec<(i64, f32)>,
}

/// What the player brains said, until their puppets are known.
#[derive(Default)]
struct Brains {
    by_handle: BTreeMap<u32, Brain>,
}

impl Brains {
    fn apply(&mut self, handle: u32, t: i64, body: &[u8]) {
        if body.is_empty() {
            return;
        }
        let m = decode_members(body, &members::BRAIN_KINDS);
        let Brain { puppet, pitch } = self.by_handle.entry(handle).or_default();
        if let Some(p) = m.get(BRAIN_PUPPET).and_then(Value::as_u32) {
            *puppet = Some(p);
            if pitch.is_empty() {
                pitch.push((t, 0.0));
            }
        }
        // an update without the pitch leaves it as it was
        if let Some(v) = m.get(BRAIN_PITCH).and_then(Value::as_f32)
            && pitch.last().is_none_or(|(_, old)| *old != v)
        {
            pitch.push((t, v));
        }
    }

    fn tracks(self) -> impl Iterator<Item = (u32, Vec<(i64, f32)>)> {
        self.by_handle
            .into_values()
            .filter_map(|b| Some((b.puppet?, b.pitch)))
    }
}

/// A level door at one moment, as the server last said.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DoorSample {
    /// 1 closed, 2 closing, 3 opening, 4 open (`None`: not sent, the level's own state).
    pub state: Option<u32>,
    /// Seconds into the current animation, as last sent.
    pub offset: f32,
    /// Locked, when sent.
    pub locked: Option<bool>,
}

/// The timeline of a whole demo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    /// The demo's header time (`Time` units); [`Timeline::seconds`] counts from it.
    pub start_time: i64,
    /// The time of the last block.
    pub end_time: i64,
    /// The block times, in order (the original's simulation steps).
    pub step_times: Vec<i64>,
    /// Every entity record, in order of appearance.
    pub entities: Vec<EntityRecord>,
    /// The string table at the end of the stream.
    pub strings: BTreeMap<u32, String>,
    /// The game as it was when the recording began: its settings and statistics so far.
    pub game: Option<GameInfo>,
    /// The level-file id of the chapter the player was in when the recording began, as the
    /// player puppet says (`None`: the stream does not say).
    pub chapter: Option<u32>,
    /// Every remote call, in stream order.
    pub calls: Vec<RemoteCall>,
    /// The level's doors by their level-file id: `(time, door)`, one sample per change. Filled by
    /// [`Timeline::build_with_level`] only.
    pub doors: BTreeMap<u32, Vec<(i64, DoorSample)>>,
    /// The demo was recorded by the older build of the demos that ship with the game.
    pub shipped_build: bool,
}

/// True for the class name of a level door (`SDoorEntity`).
fn is_door(class: &str) -> bool {
    class.get(1..) == Some("DoorEntity")
}

impl Timeline {
    /// Builds the timeline.
    pub fn build(demo: &Demo) -> Timeline {
        Timeline::build_with_level(demo, |_| None)
    }

    /// [`Timeline::build`] for a caller that has the level: `level_class` gives the class name (as
    /// the world file writes it, `SDoorEntity`) of the level entity with an id. The stream does not
    /// carry the class of the entities the level holds, so without it their doors are not read and
    /// the calls on them stay unnamed.
    pub fn build_with_level<'a>(
        demo: &Demo,
        level_class: impl Fn(u32) -> Option<&'a str>,
    ) -> Timeline {
        let mut tl = Timeline {
            start_time: demo.start_time,
            end_time: demo.blocks.last().map_or(demo.start_time, |b| b.time),
            step_times: demo.blocks.iter().map(|b| b.time).collect(),
            ..Timeline::default()
        };
        let snapshot_time = demo.blocks.first().map(|b| b.time);
        let mut live: BTreeMap<u32, usize> = BTreeMap::new();
        let mut remap: BTreeMap<u32, u32> = BTreeMap::new();
        let mut player_kinds: &[Kind] = &members::PLAYER_KINDS;
        let mut brains = Brains::default();
        let mut chapter = None;
        // calls are named once the build is known; each keeps its target's class until then
        let mut targets: Vec<Option<&str>> = Vec::new();
        for (t, m) in demo.messages() {
            match m {
                Message::StringIndex { string, index } => {
                    tl.strings
                        .insert(*index, String::from_utf8_lossy(string).into_owned());
                }
                Message::RemapList(pairs) => {
                    for &(level, handle) in pairs {
                        remap.insert(handle, level);
                    }
                }
                Message::CreateEntity {
                    handle,
                    level_id,
                    class_code,
                    body,
                    ..
                } => {
                    if *class_code == GAME_INFO && tl.game.is_none() {
                        let mut game = GameInfo::default();
                        game.apply(body);
                        tl.game = Some(game);
                    }
                    let mut rec = EntityRecord::new(
                        *handle,
                        Some(*class_code),
                        (*level_id != u32::MAX).then_some(*level_id),
                        t,
                    );
                    rec.in_snapshot = Some(t) == snapshot_time;
                    tl.entities.push(rec);
                    let i = tl.entities.len() - 1;
                    live.insert(*handle, i);
                    if *class_code == PLAYER_PUPPET && !body.is_empty() {
                        // the demos shipped with the game were recorded without three members
                        if !decode_members(body, player_kinds).complete {
                            player_kinds = &members::PLAYER_KINDS_SHIPPED;
                            tl.shipped_build = true;
                        }
                    }
                    if *class_code == PLAYER_PUPPET && chapter.is_none() {
                        chapter = chapter_handle(body, player_kinds);
                    }
                    tl.apply(i, t, body, player_kinds);
                    if *class_code == BRAIN {
                        brains.apply(*handle, t, body);
                    }
                }
                Message::Update {
                    handle,
                    body,
                    initial,
                } => {
                    let i = match live.get(handle) {
                        Some(&i) => i,
                        None if *initial => {
                            let mut rec =
                                EntityRecord::new(*handle, None, remap.get(handle).copied(), t);
                            rec.in_snapshot = Some(t) == snapshot_time;
                            tl.entities.push(rec);
                            let i = tl.entities.len() - 1;
                            live.insert(*handle, i);
                            i
                        }
                        None => continue,
                    };
                    let e = &tl.entities[i];
                    if e.class_code.is_none()
                        && let Some(id) = e.level_id
                        && level_class(id).is_some_and(is_door)
                    {
                        tl.apply_door(id, t, body);
                    }
                    tl.apply(i, t, body, player_kinds);
                    if tl.entities[i].class_code == Some(BRAIN) {
                        brains.apply(*handle, t, body);
                    }
                }
                Message::DeleteEntity { handle } => {
                    if let Some(i) = live.remove(handle) {
                        tl.entities[i].deleted_at = Some(t);
                    }
                }
                Message::Rpc {
                    reliable,
                    handle,
                    function,
                    args,
                    ..
                } => {
                    let code = live.get(handle).and_then(|&i| tl.entities[i].class_code);
                    let level_id = code.is_none().then(|| remap.get(handle).copied()).flatten();
                    targets.push(match code {
                        Some(code) => calls::class_of_code(code),
                        None => level_id.and_then(&level_class),
                    });
                    tl.calls.push(RemoteCall {
                        time: t,
                        handle: *handle,
                        level_id,
                        reliable: *reliable,
                        id: *function,
                        name: None,
                        args: args.clone(),
                    });
                }
                _ => {}
            }
        }
        let shipped = tl.shipped_build;
        for (call, class) in tl.calls.iter_mut().zip(targets) {
            call.name = class.and_then(|c| calls::name_of(c, call.id, shipped));
        }
        tl.chapter = chapter.and_then(|handle| remap.get(&handle).copied());
        for (puppet, pitch) in brains.tracks() {
            if let Some(e) = tl
                .entities
                .iter_mut()
                .find(|e| e.handle == puppet && e.class_code == Some(PLAYER_PUPPET))
            {
                e.pitch_track = pitch;
            }
        }
        tl
    }

    fn apply(&mut self, i: usize, t: i64, body: &[u8], player_kinds: &[Kind]) {
        let e = &mut self.entities[i];
        let Some(code) = e.class_code else { return };
        if body.is_empty() {
            return;
        }
        if let Some(thing) = Thing::of(code) {
            Self::apply_thing(&self.strings, e, thing, t, body);
            return;
        }
        if !classes::is_puppet(code) {
            return;
        }
        let kinds = if code == PLAYER_PUPPET {
            player_kinds
        } else {
            members::kinds_of(code).unwrap_or(&crate::puppet::PUPPET_KINDS)
        };
        let before = e.state.position();
        let (heading_before, health_before, armor_before) =
            (e.state.heading, e.state.health, e.state.armor);
        let m = e.state.apply_with(body, kinds);
        if !m.complete {
            e.partial_bodies += 1;
        }
        if code == PLAYER_PUPPET {
            for (hand, member) in [(0, TOOL_RIGHT), (1, TOOL_LEFT)] {
                if let Some(ix) = m.get(member).and_then(Value::as_u32) {
                    // an empty hand is sent as an empty string (or one the table lacks)
                    let file = self.strings.get(&ix).filter(|s| !s.is_empty()).cloned();
                    if e.tool_at(hand, t) != file.as_deref() {
                        e.tool_track.push((t, hand, file));
                    }
                }
            }
        }
        if e.params.is_none()
            && let Some(ix) = e.state.params
        {
            e.params = self.strings.get(&ix).cloned();
        }
        if let Some(h) = e.state.health {
            e.min_health = Some(e.min_health.map_or(h, |m| m.min(h)));
        }
        let dead = e.state.alive == Some(false) || e.state.health.is_some_and(|h| h <= 0);
        if dead && e.died_at.is_none() {
            e.died_at = Some(t);
        }
        if let Some(p) = e.state.position()
            && before != Some(p)
        {
            e.track.push((t, p));
        }
        if let Some(h) = e.state.heading
            && heading_before != Some(h)
        {
            e.heading_track.push((t, h));
        }
        if let Some(h) = e.state.health
            && health_before != Some(h)
        {
            e.health_track.push((t, h));
        }
        if let Some(a) = e.state.armor
            && armor_before != Some(a)
        {
            e.armor_track.push((t, a));
        }
    }

    /// Folds a door's update into its samples. A member an update leaves out keeps its last value.
    fn apply_door(&mut self, level_id: u32, t: i64, body: &[u8]) {
        if body.is_empty() {
            return;
        }
        let m = decode_members(body, &members::DOOR_KINDS);
        let samples = self.doors.entry(level_id).or_default();
        let mut now = samples.last().map_or_else(DoorSample::default, |(_, s)| *s);
        if let Some(v) = m.get(0).and_then(Value::as_u32) {
            now.locked = Some(v != 0);
        }
        if let Some(v) = m.get(3).and_then(Value::as_f32) {
            now.offset = v;
        }
        if let Some(v) = m.get(4).and_then(Value::as_u32) {
            now.state = Some(v);
        }
        if samples.last().is_none_or(|(_, last)| *last != now) {
            samples.push((t, now));
        }
    }

    /// The door with level id `id` at `t`, if the stream has said anything about it by then.
    pub fn door_at(&self, id: u32, t: i64) -> Option<DoorSample> {
        let samples = self.doors.get(&id)?;
        let i = samples.partition_point(|(s, _)| *s <= t);
        i.checked_sub(1).map(|i| samples[i].1)
    }

    /// Applies a body to a thing that is not a puppet: its position, and a projectile's
    /// parameter file.
    fn apply_thing(
        strings: &BTreeMap<u32, String>,
        e: &mut EntityRecord,
        thing: Thing,
        t: i64,
        body: &[u8],
    ) {
        let m = decode_members(body, thing.kinds());
        if !m.complete {
            e.partial_bodies += 1;
        }
        if thing == Thing::Projectile
            && e.params.is_none()
            && let Some(ix) = m.get(PROJECTILE_PARAMS).and_then(Value::as_u32)
        {
            e.params = strings.get(&ix).cloned();
        }
        if thing == Thing::Item
            && let Some(ix) = m.get(ITEM_BODY).and_then(Value::as_u32)
        {
            e.model = strings.get(&ix).filter(|s| !s.is_empty()).cloned();
        }
        let Some((now, original)) = thing.position_members() else {
            return;
        };
        let read = |first: u8| [0, 1, 2].map(|k| m.get(first + k).and_then(Value::as_f32));
        let mut sent = read(now);
        // a create that carries no placement says where it was through the original one
        if sent == [None; 3] && e.track.is_empty() {
            sent = original.map_or([None; 3], read);
        }
        if sent == [None; 3] {
            return;
        }
        for (axis, v) in e.placed.iter_mut().zip(sent) {
            *axis = v.or(*axis);
        }
        // a member a create leaves out is the class's default, which for a position is 0
        let p = e.placed.map(|v| v.unwrap_or(0.0));
        if e.track.last().is_none_or(|(_, q)| *q != p) {
            e.track.push((t, p));
        }
    }

    /// Seconds from the demo's header time to `t`.
    pub fn seconds(&self, t: i64) -> f64 {
        seconds_between(self.start_time, t)
    }

    /// The puppet records (player, enemies, NPCs).
    pub fn puppets(&self) -> impl Iterator<Item = &EntityRecord> {
        self.entities
            .iter()
            .filter(|e| e.class_code.is_some_and(classes::is_puppet))
    }

    /// The (first) player puppet.
    pub fn player(&self) -> Option<&EntityRecord> {
        self.entities.iter().find(|e| e.role() == Role::Player)
    }

    /// How many entities of `role` are alive at `t`.
    pub fn alive_count(&self, role: Role, t: i64) -> usize {
        self.entities
            .iter()
            .filter(|e| e.role() == role && e.alive_at(t))
            .count()
    }
}
