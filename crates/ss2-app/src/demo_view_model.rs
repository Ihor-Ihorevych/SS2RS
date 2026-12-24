//! The model of `ss2-app --demo-view` (T11-019): what each side's entities were doing at a moment of the
//! demo, the playback clock and the viewer's keys. No GPU and no window here: everything is tested without them.
//!
//! Two sets of [`Ghost`]s are compared in one picture: the **original**'s (what the demo's server recorded:
//! `ss2_format_dem::timeline`) and **ours** (what our simulation did while the original's player path was
//! replayed on it, `demo_view_sim`). Both are reduced to the same thing, a track of position and heading samples
//! over the demo's timeline (seconds from the recording's first step), so one lookup ([`Ghost::at`]) and one
//! renderer serve both.

use std::collections::BTreeMap;

use ss2_core::math::{Mat4, Vec3};
use ss2_format_dem::classes::class_name;
use ss2_format_dem::members::Thing;
use ss2_format_dem::timeline::{DoorSample, EntityRecord, Role, Timeline};
use ss2_game::weapon_data::weapon_named;
use ss2_platform_api::KeyCode;
use ss2_ui::{CANVAS_H, CANVAS_W};

/// The longest gap between two samples that is still interpolated across. A longer one means the entity was not
/// being sent (the original only sends what is relevant to its recorder) or jumped, and sliding it across the gap
/// would show a walk that never happened: it holds the earlier sample instead.
pub(crate) const MAX_LERP_GAP: f64 = 0.3;

/// A moving entity is walking above this horizontal speed (units per second).
pub(crate) const WALK_SPEED: f32 = 0.5;
/// ... and running above this one.
pub(crate) const RUN_SPEED: f32 = 6.0;

/// Which simulation an entity belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    /// Recorded by the original game's server.
    Original,
    /// Simulated by our engine.
    Ours,
}

/// One moment of an entity's track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Sample {
    /// Seconds from the recording's first step.
    pub t: f64,
    /// Where it stood.
    pub pos: Vec3,
    /// Its heading in radians, in the engine's own convention (0 faces -Z, positive turns towards -X: the original's
    /// heading member agrees, measured over the enemies of `Demo_0001`).
    pub yaw: f32,
}

/// What an entity was doing at one moment ([`Ghost::at`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct GhostState {
    /// Interpolated position.
    pub pos: Vec3,
    /// Interpolated heading.
    pub yaw: f32,
    /// Horizontal speed in units per second (zero across a gap).
    pub speed: f32,
    /// Not dead yet.
    pub alive: bool,
    /// Seconds since it died (`None` while alive).
    pub since_death: Option<f32>,
    /// Its health, when known.
    pub health: Option<i32>,
}

/// One entity of either side, over the whole demo.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Ghost {
    /// Which simulation it is from.
    pub side: Side,
    /// Enemy, NPC, player...
    pub role: Role,
    /// How big it is drawn: the puppet's stretch (T09-147), 1 where it is not known.
    pub stretch: f32,
    /// The parameter file (`Content/.../BullSoldier.ep`) the model comes from.
    pub params: Option<String>,
    /// The short name for labels.
    pub name: String,
    /// When it first existed (seconds).
    pub appears: f64,
    /// When it stopped existing (deleted, or its corpse cleaned up).
    pub gone: Option<f64>,
    /// When it died.
    pub died: Option<f64>,
    /// Position and heading samples, in time order.
    pub track: Vec<Sample>,
    /// Health changes `(t, health)`, in time order.
    pub health: Vec<(f64, i32)>,
}

/// The last value of a step series at or before `t`.
pub(crate) fn step_value<T: Copy>(series: &[(f64, T)], t: f64) -> Option<T> {
    let i = series.partition_point(|(s, _)| *s <= t);
    i.checked_sub(1).map(|i| series[i].1)
}

fn lerp_angle(a: f32, b: f32, u: f32) -> f32 {
    let mut d = (b - a) % std::f32::consts::TAU;
    if d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    } else if d < -std::f32::consts::PI {
        d += std::f32::consts::TAU;
    }
    a + d * u
}

impl Ghost {
    /// What the entity was doing at `t` seconds: `None` before it appeared and once it is gone.
    pub(crate) fn at(&self, t: f64) -> Option<GhostState> {
        if t < self.appears || self.gone.is_some_and(|g| t >= g) {
            return None;
        }
        let first = self.track.first()?;
        let i = self.track.partition_point(|s| s.t <= t);
        let (pos, yaw, speed) = if i == 0 {
            (first.pos, first.yaw, 0.0)
        } else if i == self.track.len() {
            let last = self.track[i - 1];
            (last.pos, last.yaw, 0.0)
        } else {
            let (a, b) = (self.track[i - 1], self.track[i]);
            let span = b.t - a.t;
            if span <= MAX_LERP_GAP && span > 0.0 {
                let u = ((t - a.t) / span) as f32;
                let moved = Vec3::new(b.pos.x - a.pos.x, 0.0, b.pos.z - a.pos.z).length();
                (
                    a.pos.lerp(b.pos, u),
                    lerp_angle(a.yaw, b.yaw, u),
                    moved / span as f32,
                )
            } else {
                (a.pos, a.yaw, 0.0)
            }
        };
        let alive = self.died.is_none_or(|d| t < d);
        Some(GhostState {
            pos,
            yaw,
            speed,
            alive,
            since_death: self.died.filter(|&d| t >= d).map(|d| (t - d) as f32),
            health: step_value(&self.health, t),
        })
    }

    /// Whether the entity exists and is alive at `t`.
    pub(crate) fn alive_at(&self, t: f64) -> bool {
        self.at(t).is_some_and(|s| s.alive)
    }

    /// The original's entity `e` of `tl` as a ghost: its position and heading tracks merged on one time line.
    pub(crate) fn from_original(tl: &Timeline, e: &EntityRecord) -> Ghost {
        let mut times: Vec<i64> = e
            .track
            .iter()
            .map(|s| s.0)
            .chain(e.heading_track.iter().map(|s| s.0))
            .collect();
        times.sort_unstable();
        times.dedup();
        let mut track = Vec::with_capacity(times.len());
        for t in times {
            let Some(pos) = e.position_at(t) else {
                continue;
            };
            track.push(Sample {
                t: tl.seconds(t),
                pos: Vec3::from(pos),
                yaw: e.heading_at(t).unwrap_or(0.0),
            });
        }
        Ghost {
            side: Side::Original,
            role: e.role(),
            stretch: 1.0,
            params: e.params.clone(),
            name: e.params_name().unwrap_or("?").to_string(),
            appears: tl.seconds(e.created_at),
            gone: e.deleted_at.map(|t| tl.seconds(t)),
            died: e.died_at.map(|t| tl.seconds(t)),
            track,
            health: e
                .health_track
                .iter()
                .map(|&(t, h)| (tl.seconds(t), h))
                .collect(),
        }
    }
}

/// The original's projectiles and run-time pickups, as ghosts that only move and vanish (the level's own
/// pickups arrive without a class in the stream and are not among them). The flag is true for a projectile.
pub(crate) fn things(tl: &Timeline, level_items: &[LevelItem]) -> Vec<(bool, Ghost)> {
    tl.entities
        .iter()
        // the level's own pickups are drawn where the level has them
        .filter(|e| {
            e.level_id
                .is_none_or(|id| level_items.iter().all(|i| i.level_id != id))
        })
        .filter_map(|e| {
            let projectile = match e.thing()? {
                Thing::Projectile => true,
                Thing::Item => false,
                Thing::Weapon | Thing::Debris | Thing::Prop => return None,
            };
            let mut ghost = Ghost::from_original(tl, e);
            if e.params.is_none() {
                let class = e.class_code.and_then(class_name).unwrap_or("?");
                ghost.name = class.trim_end_matches("Entity").to_string();
            }
            if !projectile {
                // A dropped pickup's model is its body, not a parameter file; a picked one is gone.
                ghost.params = e.model.clone();
                ghost.gone = picked_at(tl, e).map(|t| tl.seconds(t)).or(ghost.gone);
            }
            Some((projectile, ghost))
        })
        .collect()
}

/// When the original said the pickup `e` was picked up.
pub(crate) fn picked_at(tl: &Timeline, e: &EntityRecord) -> Option<i64> {
    tl.calls
        .iter()
        .find(|c| c.name == Some("OnItemPicked") && c.handle == e.handle && e.exists_at(c.time))
        .map(|c| c.time)
}

/// A pickup the level itself holds, where our loading of the level has it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LevelItem {
    /// The entity's id in the level file.
    pub level_id: u32,
    /// The model (or wrapper) file it shows.
    pub model: String,
    /// Where and how it is drawn.
    pub transform: Mat4,
    /// When the original's player (or anyone) took it.
    pub gone: Option<f64>,
}

/// When each level pickup among `items` was taken or deleted in the recording.
pub(crate) fn mark_taken(tl: &Timeline, items: &mut [LevelItem]) {
    for item in items {
        item.gone = tl
            .entities
            .iter()
            .filter(|e| e.level_id == Some(item.level_id))
            .find_map(|e| picked_at(tl, e).or(e.deleted_at))
            .map(|t| tl.seconds(t));
    }
}

/// How open (0 closed to 1 open) a door with an opening clip of `duration` seconds is when the
/// original last said `sample`. A door it never spoke of stands as the level has it: closed.
pub(crate) fn door_openness(sample: Option<DoorSample>, duration: f32) -> f32 {
    let Some(sample) = sample else {
        return 0.0;
    };
    let along = if duration > 0.0 {
        (sample.offset / duration).clamp(0.0, 1.0)
    } else {
        1.0
    };
    match sample.state {
        Some(2) => 1.0 - along,
        Some(3) => along,
        Some(4) => 1.0,
        _ => 0.0,
    }
}

/// Links each original enemy alive at `t` to our nearest living enemy of the same kind (several may
/// share one of ours): `(index of the original, index of ours)` into `ghosts`.
pub(crate) fn links(ghosts: &[Ghost], t: f64) -> Vec<(usize, usize)> {
    let alive = |side: Side| {
        ghosts.iter().enumerate().filter_map(move |(i, g)| {
            let s = g.at(t)?;
            (g.side == side && g.role == Role::Enemy && s.alive).then_some((i, g, s.pos))
        })
    };
    alive(Side::Original)
        .filter_map(|(i, g, at)| {
            alive(Side::Ours)
                .filter(|(_, o, _)| o.name.eq_ignore_ascii_case(&g.name))
                .min_by(|a, b| {
                    (a.2 - at)
                        .length_squared()
                        .total_cmp(&(b.2 - at).length_squared())
                })
                .map(|(j, _, _)| (i, j))
        })
        .collect()
}

/// The direction a shot with `track` flies at `t` (a unit vector): from the sample before `t` to the
/// one after it, the first or last step at the ends; `-Z` for a shot that never moved.
pub(crate) fn flight_direction(track: &[Sample], t: f64) -> Vec3 {
    let i = track
        .partition_point(|s| s.t <= t)
        .clamp(1, track.len().saturating_sub(1).max(1));
    match (track.get(i - 1), track.get(i)) {
        (Some(a), Some(b)) => (b.pos - a.pos).try_normalize().unwrap_or(Vec3::NEG_Z),
        _ => Vec3::NEG_Z,
    }
}

/// Whether the tool file is the left hand's (`..._L.ctl`).
fn is_left(file: &str) -> bool {
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    stem.ends_with("_L") || stem.ends_with("_l")
}

/// The short name of a weapon's tool file (`.../PlayerWeapon_DoubleShotgun_L.ctl`: `DoubleShotgun`).
fn weapon_name(file: &str) -> &str {
    let name = file.rsplit('/').next().unwrap_or(file);
    let name = name.strip_suffix(".ctl").unwrap_or(name);
    let name = name.strip_prefix("PlayerWeapon_").unwrap_or(name);
    name.strip_suffix("_R")
        .or_else(|| name.strip_suffix("_L"))
        .unwrap_or(name)
}

/// The scrub bar on the canvas: its left edge, top, width and height.
pub(crate) const BAR_X: f32 = 24.0;
/// See [`BAR_X`].
pub(crate) const BAR_Y: f32 = CANVAS_H - 40.0;
/// See [`BAR_X`].
pub(crate) const BAR_W: f32 = CANVAS_W - 48.0;
/// See [`BAR_X`].
pub(crate) const BAR_H: f32 = 14.0;

/// How many ghosts of `side` and `role` are alive at `t`.
pub(crate) fn alive_count(ghosts: &[Ghost], side: Side, role: Role, t: f64) -> usize {
    ghosts
        .iter()
        .filter(|g| g.side == side && g.role == role && g.alive_at(t))
        .count()
}

/// The speeds the keys choose between.
pub(crate) const SPEEDS: [f32; 3] = [0.25, 1.0, 4.0];

/// The playback clock: where in the demo we are, and how fast it runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Playback {
    /// Seconds from the recording's first step.
    pub time: f64,
    /// The demo's length in seconds.
    pub duration: f64,
    /// Held: the clock does not advance.
    pub paused: bool,
    speed: usize,
}

impl Playback {
    /// A clock at the start of a demo of `duration` seconds, playing at normal speed.
    pub(crate) fn new(duration: f64) -> Self {
        Self {
            time: 0.0,
            duration: duration.max(0.0),
            paused: false,
            speed: 1,
        }
    }

    /// The speed factor (0.25, 1 or 4).
    pub(crate) fn speed(&self) -> f32 {
        SPEEDS[self.speed]
    }

    /// Choose one of [`SPEEDS`] by index (an index past the end is the fastest).
    pub(crate) fn set_speed_index(&mut self, index: usize) {
        self.speed = index.min(SPEEDS.len() - 1);
    }

    /// One speed up or down.
    pub(crate) fn step_speed(&mut self, up: bool) {
        self.speed = if up {
            (self.speed + 1).min(SPEEDS.len() - 1)
        } else {
            self.speed.saturating_sub(1)
        };
    }

    /// Run the clock for `dt` seconds of real time; the demo's end holds (and pauses).
    pub(crate) fn advance(&mut self, dt: f32) {
        if self.paused || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.time += f64::from(dt * self.speed());
        if self.time >= self.duration {
            self.time = self.duration;
            self.paused = true;
        }
    }

    /// Move the clock by `delta` seconds (negative: back), staying inside the demo.
    pub(crate) fn scrub(&mut self, delta: f64) {
        self.time = (self.time + delta).clamp(0.0, self.duration);
    }

    /// Put the clock at `t` seconds, staying inside the demo.
    pub(crate) fn seek(&mut self, t: f64) {
        self.time = t.clamp(0.0, self.duration);
    }
}

/// Where the camera is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CameraMode {
    /// In the original player's eyes.
    Follow,
    /// The free-fly camera.
    Free,
}

/// Which sides are on screen, and how.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum View {
    /// Both sides in one picture.
    Overlaid,
    /// The original's in the left half, ours in the right, one camera.
    Split,
    /// The original's alone.
    Original,
    /// Ours alone.
    Ours,
}

impl View {
    /// The view named on the command line (`--view`).
    pub(crate) fn named(name: &str) -> Option<View> {
        match name {
            "overlay" => Some(View::Overlaid),
            "split" => Some(View::Split),
            "original" => Some(View::Original),
            "ours" => Some(View::Ours),
            _ => None,
        }
    }
}

/// The viewer's controls: the clock, the camera mode and what is shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Controls {
    /// The clock.
    pub playback: Playback,
    /// Where the camera is.
    pub camera: CameraMode,
    /// Draw the original's entities.
    pub show_original: bool,
    /// Draw our entities.
    pub show_ours: bool,
    /// Each side in its own half of the picture (both shown).
    pub split: bool,
    /// Join each original enemy to our nearest of the same kind.
    pub links: bool,
    /// Draw the labels (type, health).
    pub labels: bool,
    /// Draw a box and heading line for every entity, models or not.
    pub boxes: bool,
    /// The free camera rises (the key E; Space pauses here).
    pub rise: bool,
    shift: bool,
    /// The mouse button went down on the scrub bar and is still held.
    pub dragging: bool,
    /// Where the pointer is, on the canvas.
    cursor: (f32, f32),
}

impl Controls {
    /// The controls at the start of a demo of `duration` seconds.
    pub(crate) fn new(duration: f64) -> Self {
        Self {
            playback: Playback::new(duration),
            camera: CameraMode::Follow,
            show_original: true,
            show_ours: true,
            split: false,
            links: true,
            labels: true,
            boxes: false,
            rise: false,
            shift: false,
            dragging: false,
            cursor: (0.0, 0.0),
        }
    }

    /// Show the sides as `view` says.
    pub(crate) fn set_view(&mut self, view: View) {
        self.split = view == View::Split;
        self.show_original = view != View::Ours;
        self.show_ours = view != View::Original;
    }

    /// The next view of the key V: overlaid, split, the original alone, ours alone. With both sides switched off
    /// (O and U) it starts over.
    fn next_view(&mut self) {
        self.set_view(match (self.split, self.show_original, self.show_ours) {
            (true, ..) => View::Original,
            (false, true, true) => View::Split,
            (false, true, false) => View::Ours,
            (false, false, _) => View::Overlaid,
        });
    }

    /// What is on screen, in words.
    pub(crate) fn view_name(&self) -> &'static str {
        match (self.split, self.show_original, self.show_ours) {
            (true, ..) => "split (original left, ours right)",
            (false, true, true) => "overlaid",
            (false, true, false) => "original alone",
            (false, false, true) => "ours alone",
            (false, false, false) => "neither side",
        }
    }

    /// The line of help at the bottom of the window.
    pub(crate) fn help(&self) -> String {
        format!("V view: {}  |  {HELP}", self.view_name())
    }

    /// The controls of the left and the right half of the split view: the original's side and ours, each alone.
    pub(crate) fn halves(&self) -> [Controls; 2] {
        [View::Original, View::Ours].map(|view| {
            let mut half = *self;
            half.set_view(view);
            half
        })
    }

    /// The pointer is at `(x, y)` on the canvas; a drag on the scrub bar follows it.
    pub(crate) fn pointer_moved(&mut self, x: f32, y: f32) {
        self.cursor = (x, y);
        if self.dragging {
            self.seek_to_pointer();
        }
    }

    /// The left button went down or up: down on the scrub bar (or just around it) goes to that moment.
    /// The free camera has the pointer captured, so there is nothing to click there.
    pub(crate) fn pointer_button(&mut self, pressed: bool) {
        let (x, y) = self.cursor;
        self.dragging = pressed
            && self.camera == CameraMode::Follow
            && (BAR_Y - 16.0..=BAR_Y + BAR_H + 16.0).contains(&y)
            && (BAR_X - 16.0..=BAR_X + BAR_W + 16.0).contains(&x);
        if self.dragging {
            self.seek_to_pointer();
        }
    }

    fn seek_to_pointer(&mut self) {
        let fraction = ((self.cursor.0 - BAR_X) / BAR_W).clamp(0.0, 1.0);
        self.playback
            .seek(f64::from(fraction) * self.playback.duration);
    }

    /// Take a key. Returns whether the viewer used it (the movement keys of the free camera are left to
    /// `PlayControls`, which sees every key as well).
    pub(crate) fn key(&mut self, key: KeyCode, pressed: bool) -> bool {
        match key {
            KeyCode::ShiftLeft | KeyCode::ShiftRight => {
                self.shift = pressed;
                return false;
            }
            KeyCode::E => {
                self.rise = pressed;
                return true;
            }
            _ => {}
        }
        if !pressed {
            return false;
        }
        let jump = if self.shift { 5.0 } else { 1.0 };
        let p = &mut self.playback;
        match key {
            KeyCode::Space | KeyCode::P => {
                // Playing again from the very end starts the demo over.
                if p.paused && p.time >= p.duration {
                    p.time = 0.0;
                }
                p.paused = !p.paused;
            }
            KeyCode::Digit1 => p.set_speed_index(0),
            KeyCode::Digit2 => p.set_speed_index(1),
            KeyCode::Digit3 => p.set_speed_index(2),
            KeyCode::BracketLeft => p.step_speed(false),
            KeyCode::BracketRight => p.step_speed(true),
            KeyCode::ArrowLeft => p.scrub(-jump),
            KeyCode::ArrowRight => p.scrub(jump),
            KeyCode::Comma => p.scrub(-0.1),
            KeyCode::Period => p.scrub(0.1),
            KeyCode::Home => p.seek(0.0),
            KeyCode::End => p.seek(p.duration),
            KeyCode::F => {
                self.camera = match self.camera {
                    CameraMode::Follow => CameraMode::Free,
                    CameraMode::Free => CameraMode::Follow,
                };
            }
            // Hiding a side is of the one picture: it leaves the split view.
            KeyCode::O => {
                self.split = false;
                self.show_original = !self.show_original;
            }
            KeyCode::U => {
                self.split = false;
                self.show_ours = !self.show_ours;
            }
            KeyCode::V => self.next_view(),
            KeyCode::K => self.links = !self.links,
            KeyCode::L => self.labels = !self.labels,
            KeyCode::B => self.boxes = !self.boxes,
            _ => return false,
        }
        true
    }
}

/// Everything the viewer shows, over the whole demo.
pub(crate) struct DemoModel {
    /// The demo's file name without its extension.
    pub name: String,
    /// The level's world path.
    pub world: String,
    /// Both sides' entities (the original's player included, ours not).
    pub ghosts: Vec<Ghost>,
    /// The original player's health over time.
    pub player_health: Vec<(f64, i32)>,
    /// The original player's armour over time.
    pub player_armor: Vec<(f64, i32)>,
    /// Our player's health and armour at each step.
    pub our_vitals: Vec<(f64, (f32, f32))>,
    /// When the original's enemies died (for the scrub bar's marks).
    pub original_deaths: Vec<f64>,
    /// The original player's view pitch over time, radians, positive looking up.
    pub player_pitch: Vec<(f64, f32)>,
    /// What the original player held: `(time, hand, tool file)`, hand 0 the right one.
    pub player_tools: Vec<(f64, u8, Option<String>)>,
    /// The original's projectiles (flag true) and run-time pickups.
    pub things: Vec<(bool, Ghost)>,
    /// The level's own pickups.
    pub level_items: Vec<LevelItem>,
    /// What the original said of the level's doors, by level id: `(time, door)`.
    pub doors: BTreeMap<u32, Vec<(f64, DoorSample)>>,
    /// The recording's length in seconds.
    pub duration: f64,
}

impl DemoModel {
    /// The original player's ghost.
    pub(crate) fn player(&self) -> Option<&Ghost> {
        self.ghosts
            .iter()
            .find(|g| g.side == Side::Original && g.role == Role::Player)
    }

    /// The weapons the original player held at `t`, right and left, as weapon numbers.
    pub(crate) fn held_weapons(&self, t: f64) -> [Option<u16>; 2] {
        self.held_files(t)
            .map(|f| f.and_then(|f| weapon_named(weapon_name(f))))
    }

    /// The tool files in the right and in the left hand at `t`. The file says which hand it is
    /// (`_R`, `_L`): the recording's two members are not in the same order in every demo.
    fn held_files(&self, t: f64) -> [Option<&str>; 2] {
        let mut held = [None; 2];
        for hand in [0, 1] {
            let file = self
                .player_tools
                .iter()
                .rev()
                .find(|(s, h, _)| *h == hand && *s <= t)
                .and_then(|(_, _, f)| f.as_deref());
            if let Some(file) = file {
                held[usize::from(is_left(file))] = Some(file);
            }
        }
        held
    }

    /// How open the door with level id `id` is at `t`, its clip `duration` seconds long.
    pub(crate) fn door_at(&self, id: u32, t: f64, duration: f32) -> f32 {
        let sample = self.doors.get(&id).and_then(|s| step_value(s, t));
        door_openness(sample, duration)
    }

    /// The level's name: the world file's name without folders or extension.
    pub(crate) fn level_name(&self) -> &str {
        let file = self.world.rsplit(['/', '\\']).next().unwrap_or(&self.world);
        file.strip_suffix(".wld").unwrap_or(file)
    }

    /// The text lines of the overlay at `t`: time and speed, the two sides' enemies alive, the players' vitals.
    pub(crate) fn overlay_lines(&self, controls: &Controls) -> Vec<String> {
        let t = controls.playback.time;
        let state = if controls.playback.paused {
            "PAUSED"
        } else {
            "playing"
        };
        let linked = links(&self.ghosts, t);
        let apart: f32 = linked
            .iter()
            .filter_map(|&(i, j)| {
                Some((self.ghosts[i].at(t)?.pos - self.ghosts[j].at(t)?.pos).length())
            })
            // (an empty `sum` is -0.0, which prints its sign)
            .fold(0.0, |a, d| a + d);
        let mut lines = vec![
            format!(
                "{} ({})  t {:.2} / {:.2} s  x{}  {}",
                self.name,
                self.level_name(),
                t,
                self.duration,
                controls.playback.speed(),
                state
            ),
            format!(
                "enemies alive: ORIGINAL {}  OURS {}   NPCs: {} / {}   linked {} ({:.1} apart)",
                alive_count(&self.ghosts, Side::Original, Role::Enemy, t),
                alive_count(&self.ghosts, Side::Ours, Role::Enemy, t),
                alive_count(&self.ghosts, Side::Original, Role::Npc, t),
                alive_count(&self.ghosts, Side::Ours, Role::Npc, t),
                linked.len(),
                apart / linked.len().max(1) as f32,
            ),
        ];
        let health = step_value(&self.player_health, t).map_or("?".to_string(), |h| h.to_string());
        let armor = step_value(&self.player_armor, t).unwrap_or(0);
        let ours = step_value(&self.our_vitals, t)
            .map_or("?".to_string(), |(h, a)| format!("{h:.0}/{a:.0}"));
        lines.push(format!(
            "player health/armour: original {health}/{armor}  ours {ours}"
        ));
        let [right, left] = self.held_files(t).map(|f| f.map_or("-", weapon_name));
        lines.push(format!("original holds: right {right}  left {left}"));
        lines
    }
}

/// The keys, shown at the bottom of the window after the view's name ([`Controls::help`]).
pub(crate) const HELP: &str = "Space pause  1/2/3 speed  arrows scrub (Shift: 5 s)  , .  Home/End  F camera  O/U/L/B/K show  drag bar  F12 shot";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v_goes_through_the_four_views_and_the_help_line_names_each() {
        let mut c = Controls::new(10.0);
        let mut seen = vec![(c.split, c.show_original, c.show_ours)];
        for name in ["split", "original alone", "ours alone", "overlaid"] {
            assert!(c.key(KeyCode::V, true));
            assert!(
                c.help().starts_with(&format!("V view: {name}")),
                "{}",
                c.help()
            );
            seen.push((c.split, c.show_original, c.show_ours));
        }
        assert_eq!(
            seen,
            [
                (false, true, true),
                (true, true, true),
                (false, true, false),
                (false, false, true),
                (false, true, true),
            ]
        );
    }

    #[test]
    fn each_half_of_the_split_view_shows_one_side() {
        let mut c = Controls::new(10.0);
        c.set_view(View::Split);
        let [left, right] = c.halves();
        assert!(left.show_original && !left.show_ours && !left.split);
        assert!(right.show_ours && !right.show_original && !right.split);
        // O leaves the split view.
        c.key(KeyCode::O, true);
        assert_eq!((c.split, c.view_name()), (false, "ours alone"));
    }

    fn ghost(track: &[(f64, f32, f32)]) -> Ghost {
        Ghost {
            side: Side::Original,
            role: Role::Enemy,
            stretch: 1.0,
            params: None,
            name: "Test".to_string(),
            appears: track[0].0,
            gone: None,
            died: None,
            track: track
                .iter()
                .map(|&(t, x, yaw)| Sample {
                    t,
                    pos: Vec3::new(x, 0.0, 0.0),
                    yaw,
                })
                .collect(),
            health: vec![(1.0, 100), (3.0, 40)],
        }
    }

    #[test]
    fn position_and_heading_are_interpolated_between_samples() {
        let g = ghost(&[(1.0, 0.0, 0.0), (1.2, 10.0, 1.0)]);
        let s = g.at(1.1).unwrap();
        assert!((s.pos.x - 5.0).abs() < 1e-4 && (s.yaw - 0.5).abs() < 1e-4);
        assert!((s.speed - 50.0).abs() < 1e-2, "10 units in 0.2 s");
        assert_eq!(g.at(1.0).unwrap().pos.x, 0.0);
        assert!(g.at(0.5).is_none(), "not there yet");
        assert_eq!(g.at(9.0).unwrap().pos.x, 10.0, "the last sample holds");
        assert_eq!(g.at(9.0).unwrap().speed, 0.0);
    }

    #[test]
    fn the_heading_takes_the_short_way_round() {
        let g = ghost(&[(0.0, 0.0, 3.0), (0.1, 0.0, -3.0)]);
        let yaw = g.at(0.05).unwrap().yaw;
        // halfway from 3.0 to -3.0 across pi is 3.14..., not 0
        assert!(yaw.abs() > 3.0, "{yaw}");
    }

    #[test]
    fn a_long_gap_holds_the_earlier_sample_instead_of_sliding() {
        let g = ghost(&[(0.0, 0.0, 0.0), (5.0, 100.0, 0.0)]);
        assert_eq!(g.at(2.5).unwrap().pos.x, 0.0);
        assert_eq!(g.at(5.0).unwrap().pos.x, 100.0);
    }

    #[test]
    fn dead_and_gone_follow_the_recorded_times() {
        let mut g = ghost(&[(1.0, 0.0, 0.0), (9.0, 0.0, 0.0)]);
        g.died = Some(4.0);
        g.gone = Some(6.0);
        assert!(g.at(3.9).unwrap().alive && g.at(3.9).unwrap().since_death.is_none());
        let dead = g.at(4.5).unwrap();
        assert!(!dead.alive);
        assert!((dead.since_death.unwrap() - 0.5).abs() < 1e-6);
        assert!(g.at(6.0).is_none(), "gone from its delete on");
        assert!(g.alive_at(2.0) && !g.alive_at(5.0) && !g.alive_at(7.0) && !g.alive_at(0.0));
        assert_eq!(g.at(2.0).unwrap().health, Some(100));
        assert_eq!(g.at(3.5).unwrap().health, Some(40));
    }

    #[test]
    fn the_clock_runs_at_the_chosen_speed_and_stops_at_the_end() {
        let mut p = Playback::new(10.0);
        p.advance(1.0);
        assert_eq!(p.time, 1.0);
        p.set_speed_index(2);
        p.advance(1.0);
        assert_eq!(p.time, 5.0, "x4");
        p.set_speed_index(0);
        p.advance(2.0);
        assert_eq!(p.time, 5.5, "x0.25");
        p.paused = true;
        p.advance(1.0);
        assert_eq!(p.time, 5.5, "paused");
        p.paused = false;
        p.set_speed_index(2);
        p.advance(10.0);
        assert_eq!((p.time, p.paused), (10.0, true), "the end holds and pauses");
        p.scrub(-100.0);
        assert_eq!(p.time, 0.0);
        p.seek(99.0);
        assert_eq!(p.time, 10.0);
        let mut q = Playback::new(1.0);
        q.step_speed(true);
        q.step_speed(true);
        assert_eq!(q.speed(), 4.0);
        q.step_speed(false);
        q.step_speed(false);
        q.step_speed(false);
        assert_eq!(q.speed(), 0.25);
        q.advance(f32::NAN);
        assert_eq!(q.time, 0.0);
    }

    #[test]
    fn the_keys_pause_scrub_change_speed_and_toggle_things() {
        let mut c = Controls::new(60.0);
        assert!(c.key(KeyCode::Space, true));
        assert!(c.playback.paused);
        assert!(c.key(KeyCode::Space, true));
        assert!(!c.playback.paused);
        c.key(KeyCode::ArrowRight, true);
        c.key(KeyCode::ArrowRight, true);
        assert_eq!(c.playback.time, 2.0);
        c.key(KeyCode::ShiftLeft, true);
        c.key(KeyCode::ArrowRight, true);
        assert_eq!(c.playback.time, 7.0, "shift scrubs five seconds");
        c.key(KeyCode::ShiftLeft, false);
        c.key(KeyCode::ArrowLeft, true);
        assert_eq!(c.playback.time, 6.0);
        c.key(KeyCode::Period, true);
        assert!((c.playback.time - 6.1).abs() < 1e-9);
        c.key(KeyCode::Digit3, true);
        assert_eq!(c.playback.speed(), 4.0);
        c.key(KeyCode::Digit1, true);
        assert_eq!(c.playback.speed(), 0.25);
        c.key(KeyCode::Digit2, true);
        assert_eq!(c.playback.speed(), 1.0);
        c.key(KeyCode::End, true);
        assert_eq!(c.playback.time, 60.0);
        c.key(KeyCode::Home, true);
        assert_eq!(c.playback.time, 0.0);
        assert_eq!(c.camera, CameraMode::Follow);
        c.key(KeyCode::F, true);
        assert_eq!(c.camera, CameraMode::Free);
        c.key(KeyCode::F, true);
        assert_eq!(c.camera, CameraMode::Follow);
        c.key(KeyCode::O, true);
        c.key(KeyCode::U, true);
        c.key(KeyCode::L, true);
        c.key(KeyCode::B, true);
        assert!(!c.show_original && !c.show_ours && !c.labels && c.boxes);
        // a release does nothing but the held keys; the free camera's keys are not the viewer's
        assert!(!c.key(KeyCode::Space, false));
        assert!(!c.key(KeyCode::W, true));
        assert!(c.key(KeyCode::E, true) && c.rise);
        c.key(KeyCode::E, false);
        assert!(!c.rise);
    }

    #[test]
    fn the_things_are_the_shots_and_the_pickups_only() {
        use ss2_format_dem::{Block, Demo, Message};
        let create = |handle: u32, class_code: u32| Message::CreateEntity {
            handle,
            level_id: u32::MAX,
            module: 0,
            class_code,
            body: Vec::new(),
        };
        // member 20 (the body model) as string 7
        let dropped = Message::CreateEntity {
            handle: 6,
            level_id: u32::MAX,
            module: 0,
            class_code: 86_274,
            body: vec![0xA5, 0xE0, 0x00],
        };
        let held_by_the_level = Message::CreateEntity {
            handle: 7,
            level_id: 900,
            module: 0,
            class_code: 86_274,
            body: Vec::new(),
        };
        let demo = Demo {
            recorder_slot: 16,
            start_time: 0,
            blocks: vec![Block {
                time: 0,
                // a projectile, a health pickup, debris, a prop, a weapon, a dropped pickup and one
                // of the level's own
                messages: vec![
                    Message::StringIndex {
                        string: b"a.mdl".to_vec(),
                        index: 7,
                    },
                    create(1, 0x16017),
                    create(2, 86_274),
                    create(3, 0x16013),
                    create(4, 0x19001),
                    create(5, 0x17016),
                    dropped,
                    held_by_the_level,
                ],
            }],
        };
        let level = [LevelItem {
            level_id: 900,
            model: "a.mdl".into(),
            transform: Mat4::IDENTITY,
            gone: None,
        }];
        let all = things(&Timeline::build(&demo), &level);
        let listed: Vec<(bool, &str, Option<&str>)> = all
            .iter()
            .map(|(projectile, g)| (*projectile, g.name.as_str(), g.params.as_deref()))
            .collect();
        assert_eq!(listed.len(), 3, "{listed:?}");
        assert!(listed[0].0);
        assert_eq!(listed[1], (false, "SHealthItemM", None));
        assert_eq!(listed[2], (false, "SHealthItemM", Some("a.mdl")));
    }

    #[test]
    fn a_click_or_drag_on_the_scrub_bar_goes_to_that_moment() {
        let mut c = Controls::new(100.0);
        c.pointer_moved(BAR_X + BAR_W * 0.25, BAR_Y + 5.0);
        c.pointer_button(true);
        assert!(c.dragging);
        assert!((c.playback.time - 25.0).abs() < 1e-3);
        c.pointer_moved(BAR_X + BAR_W * 2.0, 0.0);
        assert_eq!(c.playback.time, 100.0, "a drag may leave the bar");
        c.pointer_button(false);
        c.pointer_moved(BAR_X, BAR_Y);
        assert_eq!(c.playback.time, 100.0, "let go");
        c.pointer_moved(BAR_X, BAR_Y - 300.0);
        c.pointer_button(true);
        assert!(!c.dragging, "a click elsewhere does nothing");
        assert_eq!(c.playback.time, 100.0);
    }

    #[test]
    fn each_original_enemy_is_linked_to_our_nearest_of_its_kind() {
        let made = |side: Side, name: &str, x: f32| {
            let mut g = ghost(&[(0.0, x, 0.0), (9.0, x, 0.0)]);
            g.side = side;
            g.name = name.to_string();
            g
        };
        let mut dead = made(Side::Ours, "Kleer", 0.0);
        dead.died = Some(0.0);
        let ghosts = vec![
            made(Side::Original, "Kleer", 0.0),
            made(Side::Original, "Kleer", 10.0),
            made(Side::Original, "Kamikaze", 20.0),
            dead,
            made(Side::Ours, "Kleer", 9.0),
            made(Side::Ours, "Kleer", 30.0),
            made(Side::Ours, "Orc", 20.0),
        ];
        // both are nearest to ours at 9; no kind of ours, no link; the dead one is passed over
        assert_eq!(links(&ghosts, 1.0), vec![(0, 4), (1, 4)]);
    }

    #[test]
    fn a_door_is_as_open_as_the_original_last_said() {
        let said = |state: u32, offset: f32| {
            Some(DoorSample {
                state: Some(state),
                offset,
                locked: None,
            })
        };
        assert_eq!(door_openness(None, 0.5), 0.0);
        assert_eq!(door_openness(said(1, 0.3), 0.5), 0.0);
        assert_eq!(door_openness(said(3, 0.125), 0.5), 0.25);
        assert_eq!(door_openness(said(4, 0.0), 0.5), 1.0);
        assert_eq!(door_openness(said(2, 0.125), 0.5), 0.75);
        assert_eq!(door_openness(said(3, 0.9), 0.5), 1.0);
    }

    #[test]
    fn a_shot_looks_the_way_it_flies() {
        let g = ghost(&[(0.0, 0.0, 0.0), (0.1, 2.0, 0.0), (0.2, 4.0, 0.0)]);
        for t in [0.0, 0.05, 0.2, 9.0] {
            assert_eq!(flight_direction(&g.track, t), Vec3::X, "{t}");
        }
        assert_eq!(flight_direction(&g.track[..1], 0.0), Vec3::NEG_Z);
    }

    #[test]
    fn a_pickup_is_gone_once_the_original_took_it() {
        use ss2_format_dem::{Block, Demo, Message};
        let demo = Demo {
            recorder_slot: 16,
            start_time: 0,
            blocks: vec![
                Block {
                    time: 0,
                    messages: vec![Message::CreateEntity {
                        handle: 7,
                        level_id: 900,
                        module: 0,
                        class_code: 86_274,
                        body: Vec::new(),
                    }],
                },
                Block {
                    time: 2 << 32,
                    messages: vec![Message::Rpc {
                        reliable: false,
                        flags: 0,
                        handle: 7,
                        function: 93,
                        args: vec![0; 8],
                    }],
                },
            ],
        };
        let mut items = vec![
            LevelItem {
                level_id: 900,
                model: "a.mdl".into(),
                transform: Mat4::IDENTITY,
                gone: None,
            },
            LevelItem {
                level_id: 901,
                model: "a.mdl".into(),
                transform: Mat4::IDENTITY,
                gone: None,
            },
        ];
        mark_taken(&Timeline::build(&demo), &mut items);
        assert_eq!((items[0].gone, items[1].gone), (Some(2.0), None));
    }

    #[test]
    fn the_overlay_names_the_time_and_both_sides_counts() {
        let mut ours = ghost(&[(0.0, 0.0, 0.0), (9.0, 1.0, 0.0)]);
        ours.side = Side::Ours;
        let mut npc = ghost(&[(0.0, 0.0, 0.0)]);
        npc.role = Role::Npc;
        let model = DemoModel {
            name: "Demo_0001".into(),
            world: "Content/Levels/2_3_Branchester/2_3_Branchester.wld".into(),
            ghosts: vec![
                ghost(&[(0.0, 0.0, 0.0), (9.0, 1.0, 0.0)]),
                ghost(&[(2.0, 0.0, 0.0)]),
                ours,
                npc,
            ],
            player_health: vec![(0.0, 100), (5.0, 80)],
            player_armor: vec![(1.0, 25)],
            our_vitals: vec![(0.0, (100.0, 0.0))],
            original_deaths: vec![],
            player_pitch: vec![],
            player_tools: vec![
                (0.0, 0, Some("a/PlayerWeapon_Uzi_R.ctl".into())),
                (3.0, 1, Some("a/PlayerWeapon_Uzi_L.ctl".into())),
                (4.0, 0, None),
            ],
            things: vec![],
            level_items: vec![],
            doors: BTreeMap::new(),
            duration: 10.0,
        };
        let mut c = Controls::new(10.0);
        c.playback.seek(1.0);
        let lines = model.overlay_lines(&c);
        assert!(lines[0].contains("t 1.00 / 10.00 s") && lines[0].contains("x1"));
        assert!(lines[0].contains("(2_3_Branchester)"), "{}", lines[0]);
        assert!(
            lines[1].contains("ORIGINAL 1") && lines[1].contains("OURS 1"),
            "{}",
            lines[1]
        );
        assert!(
            lines[2].contains("original 100/25") && lines[2].contains("ours 100/0"),
            "{}",
            lines[2]
        );
        assert_eq!(lines[3], "original holds: right Uzi  left -");
        assert_eq!(model.held_weapons(3.5), [Some(4), Some(4)]);
        c.playback.seek(6.0);
        c.playback.paused = true;
        let lines = model.overlay_lines(&c);
        assert_eq!(lines[3], "original holds: right -  left Uzi");
        assert!(lines[0].contains("PAUSED"));
        assert!(lines[1].contains("ORIGINAL 2"), "{}", lines[1]);
        assert!(lines[2].contains("original 80/25"), "{}", lines[2]);
        // the left hand's file in the first member is still the left hand's
        let swapped = DemoModel {
            player_tools: vec![(0.0, 0, Some("a/PlayerWeapon_Uzi_L.ctl".into()))],
            ..model
        };
        assert_eq!(swapped.held_weapons(1.0), [None, Some(4)]);
    }
}
