//! T08-117, data-gated, does nothing unless asked: every boss fight with two players, a host (the whole app, a hosted
//! game on a clock the tool keeps) and a guest (a replica that follows the host through the real client loop, over an
//! in-memory link) that does part of the damage with the keys and the mouse a client sends. It joins the two tools
//! before it: [`super::Run`] of `campaign_guest_tests.rs` (what the guest meets compared with what the host meets) and
//! the bot of `boss_fights_tests.rs` (how a person fights each boss). Nothing is judged: it prints, and fails only on a
//! panic. Needs the game data; what it prints is game content and stays out of the repository. How to start it:
//! `docs/SCENARIOS.md`.

use super::super::boss_fights::{
    BOSSES, Role, Watch, begin_on, boss_view, env, hit_boss, max_seconds, snapshot,
};
use super::*;
use ss2_game::coop::{held, pressed};

/// What a person at a seat does with the mouse and the keys: the seat's client turns it into the input it sends.
#[derive(Clone)]
pub(super) struct Play {
    /// What he looks at.
    pub aim: Aim,
    /// Whether the fire key is down.
    pub fire: bool,
    /// The weapon he holds (its index).
    pub weapon: Option<u16>,
    /// The keys that go down in this frame.
    pub press: u16,
    /// The keys he holds besides fire.
    pub hold: u16,
    /// Movement, right, up, forward.
    pub walk: [i8; 3],
}

/// What a person looks at.
#[derive(Clone, Copy, Debug)]
pub(super) enum Aim {
    /// A character of the host's, by the host's entity; he sees it where his own game has it.
    Puppet(u64),
    /// A place.
    At(Vec3),
    /// Where he already looks.
    Nothing,
}

/// The height of a player's eye over his feet, metres.
const EYE: f32 = 1.6;

impl Play {
    fn idle() -> Self {
        Self {
            aim: Aim::Nothing,
            fire: false,
            weapon: None,
            press: 0,
            hold: 0,
            walk: [0; 3],
        }
    }

    /// The input of one frame, as the app of a client makes it: the view absolute, the weapon, the tick looked at.
    pub(super) fn input(
        &self,
        s: &PlaySession,
        seat: PlayerSlot,
        render_time: Option<u64>,
    ) -> NetInput {
        let me = s.player_info(seat);
        let target = match self.aim {
            Aim::Puppet(host) => {
                let g = s.gameplay();
                g.puppet(g.replica_local_id(host)).map(|p| p.aim_point())
            }
            Aim::At(at) => Some(at),
            Aim::Nothing => None,
        };
        let (mut yaw, mut pitch) = me.as_ref().map_or((0.0, 0.0), |p| (p.yaw, p.pitch));
        if let (Some(me), Some(at)) = (&me, target) {
            let d = at - (me.feet + Vec3::Y * EYE);
            if d.length() > 0.01 {
                yaw = (-d.x).atan2(-d.z);
                pitch = (d.y / d.length()).clamp(-1.0, 1.0).asin();
            }
        }
        let mut buttons = self.hold;
        if self.fire {
            buttons |= held::FIRE;
        }
        NetInput {
            movement: self.walk,
            yaw,
            pitch,
            buttons,
            pressed: self.press,
            weapon: crate::coop_keys::code_of(self.weapon),
            left_weapon: 0,
            view_tick: render_time.map_or(0, ss2_game::play::coop_predict::tick_at_us),
            fire_seq: s.next_fire_seq(),
        }
    }
}

/// How the guest takes part in a fight.
struct GuestBot {
    /// The seat this bot plays (T08-121: every guest of a pack takes the role of the Dragon, the Pyramid and the Transformer
    /// on his own seat; a seat that gets no ride does what it can without one).
    seat: PlayerSlot,
    place_until: f32,
    attempt: u32,
    /// The floor of the arena, for Kleerofski's hands.
    ground: f32,
    /// Since when the guest has been dead, seconds.
    dead_since: Option<f32>,
    /// The Pyramid: whether the fighter is flying back.
    back: bool,
    /// Bullets the guest's gun spent, and the count last seen.
    spent: u32,
    last_bullets: Option<u32>,
    /// The Dragon: when the use key was last pressed, and when it is to be pressed next.
    since_use: f32,
    board_at: Option<f32>,
    /// Where he looks while he waits to press the use key.
    board_look: Vec3,
    /// The Transformer: the fire key goes down and up in turn (one press a shot).
    toggle: bool,
    /// The Pyramid: how often the guest's fighter was mended.
    mended: u32,
    /// T08-118: whether he was dead in the last frame (the press that brings him back is spent on the respawn, so he
    /// lets go of fire for a frame once he lives).
    was_dead: bool,
}

impl GuestBot {
    fn new(seat: PlayerSlot) -> Self {
        Self {
            seat,
            place_until: 0.0,
            attempt: 7,
            ground: 0.0,
            dead_since: None,
            back: false,
            spent: 0,
            last_bullets: None,
            since_use: 0.0,
            board_at: None,
            board_look: Vec3::ZERO,
            toggle: false,
            mended: 0,
            was_dead: false,
        }
    }

    /// The guest's minigun, filled (a stand-in as the host bot's refill is).
    fn arm_seat(run: &mut Run, seat: PlayerSlot) {
        let cap = ss2_game::weapon_data::ammo_cap(ss2_game::weapon_data::AmmoKind::Bullets);
        if let Some(w) = run.d.playing_mut().seat_weapons.of_mut(seat) {
            w.receive_weapon(MINIGUN);
            w.ammo_mut()
                .set_cap(ss2_game::weapon_data::AmmoKind::Bullets, cap);
            w.ammo_mut()
                .add(ss2_game::weapon_data::AmmoKind::Bullets, cap);
        }
    }

    /// What the guest does in the next frame, given the fight as the host has it.
    fn decide(&mut self, run: &mut Run, role: Role) -> Play {
        let mut play = Play::idle();
        // What the guest's gun spent (counted by drops of the count; a refill is no spending).
        let bullets = run
            .d
            .playing_mut()
            .seat_weapons
            .of_mut(self.seat)
            .map(|w| w.ammo().count(ss2_game::weapon_data::AmmoKind::Bullets));
        if let (Some(before), Some(now)) = (self.last_bullets, bullets)
            && now < before
        {
            self.spent += before - now;
        }
        self.last_bullets = bullets;
        let ready = run.guests.iter().any(|g| g.seat == Some(self.seat.0))
            && run
                .d
                .session()
                .player_info(self.seat)
                .is_some_and(|p| p.alive);
        if ready {
            match role {
                Role::Pyramid => return self.pyramid(run),
                Role::Dragon => return self.dragon(run),
                Role::Transformer => return self.transformer(run),
                _ => {}
            }
        }
        let alive = run
            .d
            .session()
            .player_info(self.seat)
            .is_some_and(|p| p.alive);
        if run.guests.iter().all(|g| g.seat != Some(self.seat.0)) {
            return play;
        }
        let now = run.time();
        if !alive {
            // A dead player presses fire to come back, after a look at the screen.
            let since = *self.dead_since.get_or_insert(now);
            // T08-121: `SS2_GUEST_WAIT` is how long a guest looks at the screen (the shortest the game lets a person
            // press is 1 s, the view of the body).
            play.fire = now
                - since
                > env("SS2_GUEST_WAIT")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(2.0);
            self.was_dead = true;
            return play;
        }
        self.dead_since = None;
        if self.was_dead {
            self.was_dead = false;
            return play;
        }
        play.weapon = Some(MINIGUN);
        let Some((id, at, _, _, boss_alive, invulnerable, ..)) = boss_view(&run.d) else {
            return play;
        };
        let g = run.d.session().gameplay();
        let aim = g
            .boss()
            .and_then(|(id, _)| g.puppet(id))
            .map_or(at, |p| p.aim_point());
        // Kleerofski: the hands that are shut are shot open first.
        let hand = (role == Role::Kleerofski && !run.d.seen("CircleClosed@LastDiamond"))
            .then(|| {
                let feet = run
                    .d
                    .session()
                    .player_info(self.seat)
                    .map_or(Vec3::ZERO, |p| p.feet);
                g.diamond_hands()
                    .filter(|h| h.health() > 0)
                    .min_by(|a, b| a.centre.distance(feet).total_cmp(&b.centre.distance(feet)))
                    .map(|h| h.centre)
            })
            .flatten();
        let target = hand.unwrap_or(aim);
        let can_hurt = hand.is_some() || (boss_alive && !invulnerable);
        let busy = g.current_camera().is_some();
        if !can_hurt || busy {
            return play;
        }
        let feet = run
            .d
            .session()
            .player_info(self.seat)
            .map_or(Vec3::ZERO, |p| p.feet);
        if self.ground == 0.0 {
            self.ground = feet.y + 0.5;
        }
        if now >= self.place_until {
            let ground = self.ground;
            let spot = |n: u32| {
                if hand.is_some() {
                    let angle = n as f32 * 0.9 + 2.0;
                    let distance = 22.0 + (n % 5) as f32 * 8.0;
                    Vec3::new(
                        target.x + angle.cos() * distance,
                        ground,
                        target.z + angle.sin() * distance,
                    )
                } else {
                    let angle = n as f32 * 2.4;
                    let distance = [45.0, 25.0, 70.0, 12.0][(n / 3 % 4) as usize];
                    let up = [0.5, 3.0, 0.5, 8.0][(n / 5 % 4) as usize];
                    at + Vec3::new(angle.cos() * distance, up, angle.sin() * distance)
                }
            };
            let next = (self.attempt..self.attempt + 24)
                .find(|&n| run.d.can_shoot_from(spot(n), target))
                .unwrap_or(self.attempt);
            let to = spot(next);
            run.d
                .playing_mut()
                .session
                .as_seat(self.seat, |s| s.teleport(to));
            self.attempt = next + 1;
            self.place_until = now + 4.0;
            Self::arm_seat(run, self.seat);
        }
        let _ = id;
        play.aim = if hand.is_some() {
            Aim::At(target)
        } else {
            Aim::Puppet(id.to_u64())
        };
        play.fire = true;
        play
    }
}

impl GuestBot {
    /// The Pyramid: the fighter of the guest shoots at the crystal and flies backwards as the Pyramid walks up to it.
    fn pyramid(&mut self, run: &mut Run) -> Play {
        let mut play = Play::idle();
        let me = ss2_game::entities::player_entity_id(u32::from(self.seat.0));
        let g = run.d.session().gameplay();
        let Some((ride, _)) = g.ride_of(me) else {
            return play;
        };
        let Some((id, _)) = g.named_entities().find(|(_, n)| *n == "Pyramid") else {
            return play;
        };
        let Some(p) = g.puppet(id).filter(|p| p.alive) else {
            return play;
        };
        let crystal = p
            .world_from_model()
            .transform_point3(Vec3::new(0.0, 40.0, -28.0));
        let z = p.position.z;
        let feet = run
            .d
            .session()
            .player_info(self.seat)
            .map_or(Vec3::ZERO, |p| p.feet);
        let gap = feet.z - (z + 205.0);
        self.back = self.back != (gap < if self.back { 150.0 } else { 60.0 });
        if self.back {
            play.walk[2] = -127;
        }
        // A fighter below half is mended (counted: a stand-in for a player who looks after it, as the host's).
        if let Some(r) = run.d.playing_mut().session.gameplay_mut().puppet_mut(ride)
            && r.health < r.max_health * 0.5
        {
            r.health = r.max_health;
            self.mended += 1;
        }
        play.aim = Aim::At(crystal);
        play.fire = true;
        play
    }

    /// The Transformer: the guest boards a helicopter nobody sits in (the use key beside it) and fires its rockets, one
    /// press a shot.
    fn transformer(&mut self, run: &mut Run) -> Play {
        let mut play = Play::idle();
        let me = ss2_game::entities::player_entity_id(u32::from(self.seat.0));
        let now = run.time();
        let g = run.d.session().gameplay();
        let Some((id, at, _, _, alive, ..)) = boss_view(&run.d) else {
            return play;
        };
        if !alive {
            return play;
        }
        let aim = g.puppet(id).map_or(at, |p| p.aim_point());
        if let Some((ride, _)) = g.ride_of(me) {
            // Mended below half, as the host's is (counted, a stand-in for flying out of the way).
            if let Some(r) = run.d.playing_mut().session.gameplay_mut().puppet_mut(ride)
                && r.health < r.max_health * 0.5
            {
                r.health = r.max_health;
                self.mended += 1;
            }
            play.aim = Aim::At(aim);
            self.toggle = !self.toggle;
            play.fire = self.toggle;
            return play;
        }
        if let Some(at) = self.board_at {
            play.aim = Aim::At(self.board_look);
            if now >= at {
                self.board_at = None;
                self.since_use = now;
                play.press = pressed::USE;
            }
            return play;
        }
        if now - self.since_use < 1.0 {
            return play;
        }
        let heli = g
            .alive_puppets()
            .filter(|p| {
                p.params_path
                    .as_deref()
                    .is_some_and(|p| p.contains("PlayerHelicopter"))
            })
            .filter(|p| g.riders_of(p.entity).is_empty())
            .map(|p| p.position)
            .next();
        if let Some(heli) = heli {
            self.board_at = Some(now + 0.5);
            self.board_look = heli + Vec3::Y;
            run.d
                .playing_mut()
                .session
                .as_seat(self.seat, |s| s.teleport(heli + Vec3::new(3.0, 0.0, 0.0)));
        }
        play
    }

    /// The Dragon: arrows in the guest's hands (they are his own), then the crossbow turret when it is free, the use key
    /// to climb in and out.
    fn dragon(&mut self, run: &mut Run) -> Play {
        let mut play = Play::idle();
        let me = ss2_game::entities::player_entity_id(u32::from(self.seat.0));
        let now = run.time();
        let g = run.d.session().gameplay();
        let turret = g
            .alive_puppets()
            .find(|p| {
                p.params_path
                    .as_deref()
                    .is_some_and(|s| s.ends_with("Turret_CrossBow.ep"))
            })
            .map(|p| (p.entity, p.position));
        let boss = boss_view(&run.d).map(|b| (b.1, b.4));
        let aim = g
            .boss()
            .and_then(|(id, _)| g.puppet(id))
            .map(|p| p.aim_point());
        let arrows: Vec<Vec3> = g
            .alive_items()
            .filter(|i| {
                i.model_path
                    .as_deref()
                    .is_some_and(|m| m.ends_with("CrossBow_Item.mdl"))
            })
            .map(|i| i.position)
            .collect();
        let held = g.custom_data(me);
        let (Some((turret, turret_at)), Some((boss_at, alive))) = (turret, boss) else {
            return play;
        };
        if !alive {
            return play;
        }
        let feet = run
            .d
            .session()
            .player_info(self.seat)
            .map_or(Vec3::ZERO, |p| p.feet);
        if let Some((ride, _)) = g.ride_of(me) {
            let left = g.ride_ammo(ride, 0).unwrap_or(0);
            if left == 0 && now - self.since_use > 3.0 {
                play.press = pressed::USE;
                self.since_use = now;
                return play;
            }
            if let Some(aim) = aim {
                play.aim = Aim::At(aim);
            }
            play.fire = boss_at.distance(feet) < 120.0 && left > 0;
            return play;
        }
        if let Some(at) = self.board_at {
            // Standing beside it, looking at it for a moment before the key goes down.
            play.aim = Aim::At(turret_at + Vec3::Y);
            if now >= at {
                self.board_at = None;
                self.since_use = now;
                play.press = pressed::USE;
            }
            return play;
        }
        if now - self.since_use < 1.0 {
            return play;
        }
        let free = g.riders_of(turret).is_empty();
        let to = if held < 8 && !arrows.is_empty() {
            arrows
                .iter()
                .min_by(|a, b| a.distance(feet).total_cmp(&b.distance(feet)))
                .copied()
        } else if held > 0 && free {
            // Beside the turret, looking at it: the use key takes the ride the view points at.
            self.board_at = Some(now + 0.5);
            Some(turret_at + Vec3::new(2.0, 0.0, 0.0))
        } else {
            None
        };
        if let Some(to) = to {
            run.d
                .playing_mut()
                .session
                .as_seat(self.seat, |s| s.teleport(to));
        }
        play
    }
}

/// What the tool does to the fight at its `nth` change.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    /// Both there from the start, both shoot.
    Fight,
    /// The guest comes in at the change.
    Join,
    /// The guest is killed at the change.
    GuestDies,
    /// The host is killed at the change.
    HostDies,
    /// Both are killed at the change.
    BothDie,
    /// The guest goes (his link ends) at the change.
    GuestLeaves,
    /// T08-118: the host has spent his lives and dies: he stays dead, the guest goes on alone.
    HostOut,
    /// T08-118: the guest has spent his lives and dies: he stays dead, the host goes on alone.
    GuestOut,
    /// T08-118: both have spent their lives and die: the team is out, the host's screen says so, and after a while
    /// he takes "Continue playing" with the keys.
    Wipe,
    /// T08-118: the boss is given one hit of 10 through the damage path, and what it makes of it is printed.
    Hit,
}

impl Stage {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "fight" => Self::Fight,
            "join" => Self::Join,
            "gdie" => Self::GuestDies,
            "hdie" => Self::HostDies,
            "bdie" => Self::BothDie,
            "gleave" => Self::GuestLeaves,
            "hit" => Self::Hit,
            "hout" => Self::HostOut,
            "gout" => Self::GuestOut,
            "wipe" => Self::Wipe,
            _ => return None,
        })
    }
}

/// A hit that goes through spawn protection and a script's invulnerability (what the game's own kill uses).
const KILL_SENTINEL: f32 = 2_147_483_647.0;

/// How a duo fight ended.
struct Ended {
    died: Option<f32>,
    left: Option<f32>,
    marks: usize,
}

/// One fight of two from the arena's start to the next level, with `stage` done at its `nth` change.
/// The ammunition that is not empty, by kind.
fn ammo_of(
    inventory: &ss2_game::weapon_data::Inventory,
) -> Vec<(ss2_game::weapon_data::AmmoKind, u32)> {
    ss2_game::weapon_data::AmmoKind::ALL
        .iter()
        .map(|k| (*k, inventory.count(*k)))
        .filter(|(_, n)| *n > 0)
        .collect()
}

fn play(level: &str, stage: Stage, nth: usize, asks: &Arc<Asks>) -> Option<Ended> {
    let chapter = env("SS2_BOSSES_CHAPTER")
        .or_else(|| (level == "7_7_mental").then(|| "Boss_Fight_Chapter".to_string()));
    let difficulty = env("SS2_BOSSES_DIFFICULTY");
    let mut run = Run::start_with(level, chapter.as_deref(), asks.clone(), |a| {
        if let Some(name) = &difficulty
            && let Some(chosen) = ss2_game::difficulty::Difficulty::ALL
                .iter()
                .find(|d| format!("{d:?}").eq_ignore_ascii_case(name))
        {
            a.game.gameplay.difficulty = *chosen;
        }
    })?;
    // The host's own fight bot, as the single player's tool has it.
    let (mut w, mut bot) = begin_on(&mut run.d, level);
    // T08-118: a death waits for the fire key, as in the game (the single player's tool respawns at once, which made
    // the host die again and again in the place where he fell).
    run.d.playing_mut().session.set_respawn_on_fire(true);
    bot.keep_moving = env("SS2_DUO_STILL").is_none();
    let mut gb = GuestBot::new(GUEST);
    // T08-119: a pack of more guests (`SS2_GUEST_PACK`) shoots with the minigun beside the first one.
    let mut pack: Vec<GuestBot> = (2..=asks.pack.max(1))
        .map(|n| GuestBot::new(PlayerSlot(n as u8)))
        .collect();
    // T08-121: with a pack the team is whole at the start (`join`: all but the last, who comes at the change).
    let team = asks.pack.max(1);
    for name in super::PACK
        .iter()
        .take(if stage == Stage::Join { team - 1 } else { team })
    {
        run.join(name);
    }
    let mut step = 0u64;
    let started = Instant::now();
    let cap = max_seconds();
    let mut dead_at: Option<f32> = None;
    let mut done_at: Option<f32> = None;
    let mut reported = [false; 4];
    let mut marked = 0usize;
    let mut check_at: Vec<(f32, String)> = Vec::new();
    let mut ended_the_level = false;
    let mut continued = false;
    let mut next_who = 0.0;
    let mut traced = String::new();
    // T08-122: the boss's health lost by each seat's hits (the seat that hurt him last in the frame), and what he took back.
    let mut lost = [0.0f32; 8];
    let mut healed = 0.0f32;
    let mut boss_hp: Option<(EntityId, f32)> = None;
    let shooters = env("SS2_DUO_SHOOTERS").unwrap_or_else(|| "both".into());
    let at = env("SS2_DUO_AT").and_then(|v| v.parse::<f32>().ok());
    while run.d.on_level() && run.time() < cap {
        if dead_at.is_none() && w.alive == Some(false) {
            dead_at = Some(run.time());
        }
        // A change of the fight: say how the two sides see it a moment later.
        while marked < w.marks.len() {
            check_at.push((w.marks[marked].0 + 1.5, w.marks[marked].1.clone()));
            marked += 1;
        }
        let time = run.time();
        if let Some((from, to)) = env("SS2_DUO_TRACE").and_then(|v| {
            let (a, b) = v.split_once('-')?;
            Some((a.parse::<f32>().ok()?, b.parse::<f32>().ok()?))
        }) && time >= from
            && time <= to
        {
            let line = run.births_line();
            if line != traced {
                eprintln!("TRACE t={time:.2} {line}");
                traced = line;
            }
        }
        if time >= next_who {
            next_who = time
                + env("SS2_DUO_WHO")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(10.0);
            let boss_at = boss_view(&run.d).map(|b| b.1);
            eprintln!(
                "DUO WHO t={time:.0}: boss at {boss_at:.0?}; {} | lost to seat 0/1 {:.0}/{:.0}, took back {healed:.0} | host: fire key {}, camera {}, health {:.0}, boss open {}",
                run.who_line(),
                lost[0],
                lost[1],
                run.d.firing,
                run.d.session().gameplay().current_camera().is_some(),
                run.d.session().health(),
                boss_view(&run.d).is_some_and(|b| b.4 && !b.5)
            );
            if env("SS2_DUO_DIAG").is_some() {
                eprintln!("DUO DIAG t={time:.0}: {}", run.diag_line());
            }
        }
        if let Some(i) = check_at.iter().position(|(t, _)| *t <= time) {
            let (_, what) = check_at.remove(i);
            run.mark_line(&what);
        }
        // T08-121: `SS2_DUO_AT` is a time (seconds into the fight) to act at, for a fight with one change only (the Dragon's).
        let due = match at {
            Some(t) => time >= t,
            None => w.marks.len() > nth && w.marks[nth].0 < time,
        };
        if stage != Stage::Fight && done_at.is_none() && due {
            done_at = Some(time);
            w.say(
                &run.d,
                &format!(
                    "ACTION {stage:?} at change {nth} / {at:?} ({}); before: {} | {}",
                    w.marks.get(nth).map_or("-", |m| m.1.as_str()),
                    snapshot(&run.d),
                    run.who_line()
                ),
            );
            run.act(stage, &mut w);
        }
        if let Some(t) = done_at {
            for (i, after) in [0.5, 1.0, 5.0, 20.0].into_iter().enumerate() {
                if !reported[i] && time >= t + after {
                    reported[i] = true;
                    let boss = boss_view(&run.d).map_or("no boss".to_string(), |b| {
                        format!(
                            "boss {:.0}/{:.0} {} {}",
                            b.2,
                            b.3,
                            if b.5 { "invulnerable" } else { "open" },
                            b.6
                        )
                    });
                    w.say(
                        &run.d,
                        &format!(
                            "AFTER {after} s: {boss} | {} | {}",
                            run.who_line(),
                            snapshot(&run.d)
                        ),
                    );
                    if stage == Stage::Join {
                        let kits = run.kits_line();
                        w.say(&run.d, &format!("AFTER {after} s: {kits}"));
                    }
                }
            }
        }
        // T08-118: a team out of lives reads "Game over"; after a while the host takes "Continue playing".
        if stage == Stage::Wipe
            && let Some(t) = done_at
            && !continued
            && run.d.session().game_over()
            && time > t + 4.0
        {
            continued = true;
            w.say(
                &run.d,
                &format!(
                    "WIPE game over now; {}; {}",
                    snapshot(&run.d),
                    run.who_line()
                ),
            );
            for (key, what) in [
                (KeyCode::Escape, "the menu"),
                (KeyCode::Enter, "Continue playing"),
                (KeyCode::ArrowLeft, "the left answer"),
                (KeyCode::Enter, "Yes"),
            ] {
                run.d.key(key, true);
                run.d.key(key, false);
                w.say(
                    &run.d,
                    &format!(
                        "WIPE pressed {what}: screen {:?}, playing {}, game over {}",
                        run.d.a.menu.screen(),
                        run.d.playing().is_some(),
                        run.d.playing().is_some_and(|p| p.session.game_over())
                    ),
                );
            }
            w.say(
                &run.d,
                &format!(
                    "WIPE after continue; {}; {}",
                    snapshot(&run.d),
                    run.who_line()
                ),
            );
            run.mark_line("after the team's continue");
        }
        let Some(now) = run.before_frame() else {
            ended_the_level = true;
            break;
        };
        let play = if shooters == "host" {
            Play::idle()
        } else {
            gb.decide(&mut run, bot.role)
        };
        for g in &mut run.guests {
            if g.seat == Some(GUEST.0) {
                g.play = Some(play.clone());
            }
        }
        for other in &mut pack {
            let play = if shooters == "host" {
                Play::idle()
            } else {
                other.decide(&mut run, bot.role)
            };
            for g in &mut run.guests {
                if g.seat == Some(other.seat.0) {
                    g.play = Some(play.clone());
                }
            }
        }
        let ok = if shooters == "guest" {
            // Only the guest shoots: the host stands where he is, and the fight is watched.
            let before = run.d.refill;
            let ok = run.d.frame();
            if run.d.playing().is_some() {
                w.observe(&mut run.d, before);
            }
            ok
        } else {
            bot.step(&mut run.d, &mut w)
        };
        run.after_frame(now, ok);
        if let Some((id, _, hp, ..)) = boss_view(&run.d)
            && run.d.playing().is_some()
        {
            if let Some((was_id, was)) = boss_hp
                && was_id == id
            {
                if hp < was {
                    let seat = run
                        .d
                        .session()
                        .gameplay()
                        .puppet(id)
                        .map_or(0, |p| p.last_hurt_by_seat() as usize);
                    lost[seat.min(7)] += was - hp;
                } else {
                    healed += hp - was;
                }
            }
            boss_hp = Some((id, hp));
        }
        step += 1;
        if step.is_multiple_of(EVERY) {
            run.look();
        }
        if !ok {
            break;
        }
    }
    let _ = ended_the_level;
    let _ = pressed::USE;
    run.d.set_firing(false);
    let left = (!run.d.on_level()).then(|| run.time());
    w.say(
        &run.d,
        &format!(
            "END boss dead at {dead_at:?}, level left {}, changes {}, wall {:.0} s; {}; {}",
            !run.d.on_level(),
            w.marks.len(),
            started.elapsed().as_secs_f32(),
            snapshot(&run.d),
            run.who_line()
        ),
    );
    w.say(
        &run.d,
        &format!(
            "HITS the boss's health lost by the hits of seat 0 (the host) {:.0}, seat 1 {:.0}, others {:.0}; he took back {healed:.0}",
            lost[0],
            lost[1],
            lost[2..].iter().sum::<f32>()
        ),
    );
    w.say(
        &run.d,
        &format!(
            "the guest's gun spent {} bullets; his fighter was mended {} times (a stand-in); the host's was mended {} times",
            gb.spent, gb.mended, bot.mended
        ),
    );
    for other in &pack {
        w.say(
            &run.d,
            &format!(
                "guest {}: the gun spent {} bullets; the ride was mended {} times (a stand-in)",
                other.seat.0, other.spent, other.mended
            ),
        );
    }
    if run.d.a.level_end.is_some() {
        run.at_the_end();
    }
    for i in 0..run.guests.len() {
        let g = &run.guests[i];
        run.report(g, "duo");
    }
    Some(Ended {
        died: dead_at,
        left,
        marks: w.marks.len(),
    })
}

impl Run {
    /// T08-118: where one thing of the host (by its id) is, snapshot by snapshot: what the host's filter made of it for
    /// the first guest, what the host knows of it being sent and confirmed, and what the guest has of it. The part
    /// after the first bar is what is compared from one frame to the next.
    fn trace_line(&self, h: u64) -> String {
        let id = EntityId::from_u64(h);
        let Some(g) = self.guests.first() else {
            return "no guest".into();
        };
        let slot = PlayerSlot(g.seat.unwrap_or(1));
        let host = self.d.session();
        let hg = host.gameplay();
        let there = hg.puppet(id).map(|p| (p.alive, p.position)).or_else(|| {
            hg.alive_items()
                .find(|i| i.entity == id)
                .map(|i| (true, i.position))
        });
        let gg = g.s.gameplay();
        let local = gg.replica_local_id(h);
        let mapped = local != id;
        let has = gg.puppet(local).is_some() || gg.alive_items().any(|i| i.entity == local);
        let verdict = host.coop_verdict(slot).map_or("none".to_string(), |v| {
            format!(
                "snap {} {} {} age {} wanted {:?} chosen {} forced {} B of pool {} B",
                v.snap,
                v.class,
                if v.known {
                    if v.changed { "changed" } else { "same" }
                } else {
                    "new"
                },
                v.age,
                v.wanted.map(|(m, s)| (m, s.round())),
                v.chosen,
                v.forced_bytes,
                v.pool_bytes
            )
        });
        let sent = host.coop_sent_in(slot, id);
        let st = g.rt.link().endpoint().stats();
        let host_dist = host
            .player_info(PlayerSlot(0))
            .zip(there)
            .map(|(p, (_, at))| p.feet.distance(at).round());
        let guest_dist = host
            .player_info(slot)
            .zip(there)
            .map(|(p, (_, at))| p.feet.distance(at).round());
        let diag = hg.puppet(id).map_or_else(String::new, |p| {
            gg.replica_diag(id, hg.spawner_of(id), p.params_path.as_deref())
        });
        let acks = self.d.a.coop.as_ref().and_then(|c| c.host_acks(slot.0));
        format!(
            "host has {:?} dist host/guest {host_dist:?}/{guest_dist:?} | verdict: {verdict} | sent/had/latest {sent:?} | guest mapped {mapped} has {has} | guest says [{diag}] | host {} | transport acks {acks:?} | link whole {} delta {} thrown away {}, (last tick, applied, refused) {:?}",
            there.map(|t| t.0),
            host.coop_ack_state(slot),
            st.full_snapshots,
            st.delta_snapshots,
            st.dropped_deltas,
            g.s.replica_progress()
        )
    }

    /// T08-118: what each player can do to the fight right now (weapon, ammunition, whether the fire key is thought
    /// down, whether a hand or the boss can be hit from where he stands) and what the hands are.
    fn diag_line(&mut self) -> String {
        let guest_ammo = self.d.playing_mut().seat_weapons.of_mut(GUEST).map(|w| {
            (
                w.current(),
                w.ammo().count(ss2_game::weapon_data::AmmoKind::Bullets),
            )
        });
        let s = self.d.session();
        let g = s.gameplay();
        let mut out = String::new();
        let host = s.player_info(PlayerSlot(0));
        out += &format!(
            "host firing {} weapon {:?} bullets {:?} camera {}",
            self.d.firing,
            self.d
                .playing()
                .and_then(|p| p.weapons.as_ref())
                .and_then(|w| w.current()),
            self.d
                .playing()
                .and_then(|p| p.weapons.as_ref())
                .map(|w| w.ammo().count(ss2_game::weapon_data::AmmoKind::Bullets)),
            g.current_camera().is_some()
        );
        if let Some(p) = self.d.playing() {
            // T08-122: what stops the host's gun (`app.rs`: fire is held only when all of these are in order).
            out += &format!(
                "; host gun gates: cutscene lock lets fire {}, alive {}, weapons put down {}, hands busy {}",
                p.cutscene_lock.fire_allowed(),
                p.session.vitals().is_alive(),
                p.session.weapons_put_down(),
                p.session.hands_busy()
            );
        }
        out += &format!("; guest weapon/bullets {guest_ammo:?}");
        let boss_at = boss_view(&self.d).map(|b| (b.1, b.2, b.5, b.6));
        for (who, slot) in [("host", PlayerSlot(0)), ("guest", GUEST)] {
            if let Some(p) = s.player_info(slot) {
                let line_to_boss = boss_at.as_ref().map(|b| self.d.can_shoot_from(p.feet, b.0));
                out += &format!("; {who} feet {:.0?} line to boss {line_to_boss:?}", p.feet);
            }
        }
        let _ = host;
        let hands: Vec<String> = g
            .diamond_hands()
            .map(|h| {
                let feet = host.as_ref().map_or(Vec3::ZERO, |p| p.feet);
                format!(
                    "hand {} hp {} at {:.0?} (host line {})",
                    h.entity.to_u64(),
                    h.health(),
                    h.centre,
                    self.d.can_shoot_from(feet, h.centre)
                )
            })
            .collect();
        out += &format!("; boss {boss_at:?}; hands {hands:?}");
        out
    }

    /// What each of the two players is, in a line.
    fn who_line(&self) -> String {
        let s = self.d.session();
        let g = s.gameplay();
        let one = |slot: PlayerSlot| {
            let ride = g
                .ride_of(ss2_game::entities::player_entity_id(u32::from(slot.0)))
                .map(|(r, seat)| {
                    (
                        puppet_label(g, r),
                        seat,
                        g.ride_ammo(r, 0),
                        g.ride_ammo(r, 1),
                    )
                });
            s.player_info(slot).map_or("not seated".to_string(), |p| {
                format!(
                    "{}: {} {:.0}+{:.0} at {:.0?}, deaths {}, weapon {:?}, ride {:?}",
                    slot.0,
                    if p.alive { "alive" } else { "dead" },
                    p.health,
                    p.armor,
                    p.feet,
                    p.deaths,
                    p.held_weapon,
                    ride
                )
            })
        };
        let rides: Vec<String> = g
            .alive_puppets()
            .filter_map(|p| {
                let riders = g.riders_of(p.entity);
                (!riders.is_empty()).then(|| {
                    format!(
                        "{} at {:.0?} carries {:?}",
                        puppet_label(g, p.entity),
                        p.position,
                        riders.iter().map(|r| name_of(g, *r)).collect::<Vec<_>>()
                    )
                })
            })
            .collect();
        let guests: Vec<String> = (1..8u8)
            .map(PlayerSlot)
            .filter(|slot| s.player_info(*slot).is_some())
            .map(one)
            .collect();
        // T08-121: the nearest two of the players (a start inside another shows as a small number), and of the rides.
        let seats: Vec<(u8, Vec3)> = (0..8u8)
            .filter_map(|n| {
                s.player_info(PlayerSlot(n))
                    .filter(|p| p.alive)
                    .map(|p| (n, p.feet))
            })
            .collect();
        let mut nearest: Option<(f32, u8, u8)> = None;
        for (i, a) in seats.iter().enumerate() {
            for b in &seats[i + 1..] {
                let d = a.1.distance(b.1);
                if nearest.is_none_or(|n| d < n.0) {
                    nearest = Some((d, a.0, b.0));
                }
            }
        }
        format!(
            "host {} | guest {} | rides {rides:?} | nearest pair {}",
            one(PlayerSlot(0)),
            guests.join(" | "),
            nearest.map_or("-".to_string(), |(d, a, b)| format!("{a}-{b} {d:.1} m"))
        )
    }

    /// T08-121 (`SS2_DUO_TRACE=<from>-<to>`): each seat's life and ride, every fighter and who sits in it, and whether
    /// the level's script waits for a player to be born, in a line that changes whenever one of these does.
    fn births_line(&self) -> String {
        let s = self.d.session();
        let g = s.gameplay();
        let seats: Vec<String> = (0..8u8)
            .filter_map(|n| {
                let p = s.player_info(PlayerSlot(n))?;
                let ride = g
                    .ride_of(ss2_game::entities::player_entity_id(u32::from(n)))
                    .map_or("-".to_string(), |(r, _)| format!("{r:?}"));
                Some(format!(
                    "{n}:{}{}",
                    if p.alive { "up" } else { "DEAD" },
                    ride
                ))
            })
            .collect();
        let crafts: Vec<String> = g
            .alive_puppets()
            .filter(|p| puppet_label(g, p.entity).contains("Fighter"))
            .map(|p| {
                format!(
                    "{:?}@{:.0?} by {:?}",
                    p.entity,
                    p.position.x,
                    g.riders_of(p.entity)
                        .iter()
                        .map(|r| name_of(g, *r))
                        .collect::<Vec<_>>()
                )
            })
            .collect();
        let waits = g
            .macros()
            .awaited_events()
            .iter()
            .any(|(_, n)| n.starts_with("PlayerBorn"));
        format!(
            "seats {seats:?} crafts {crafts:?} script waits for a birth: {waits}, births owed {:?}, local seat {:?}, host: waiting to respawn {}, health {:.0}, deaths {}",
            g.births_owed(),
            s.local_slot(),
            s.waiting_to_respawn(),
            s.health(),
            s.deaths()
        )
    }

    /// How the two sides see the boss and what a player hears and reads of the fight, in a line.
    fn mark_line(&self, what: &str) {
        let Some(p) = self.d.playing() else {
            return;
        };
        let hg = p.session.gameplay();
        let boss = hg.boss().map(|(id, name)| {
            let health = hg
                .puppet(id)
                .map(|b| (b.health, b.max_health, b.alive, b.invulnerable, b.anim));
            (id, name, health)
        });
        let cut = |s: String| s.chars().take(160).collect::<String>();
        eprintln!(
            "DUO MARK t={:.1} {what}: host boss {:?}; bar {:?}; music {}",
            self.time(),
            boss,
            hg.boss_bar().map(|(t, f)| (t, (f * 100.0).round())),
            cut(format!("{:?}", hg.music_sync()))
        );
        for g in &self.guests {
            let gg = g.s.gameplay();
            let seen = boss.as_ref().and_then(|(id, ..)| {
                let local = gg.replica_local_id(id.to_u64());
                gg.puppet(local)
                    .map(|b| (b.health, b.max_health, b.alive, b.invulnerable, b.anim))
            });
            eprintln!(
                "DUO MARK t={:.1} {what}: guest {} sees boss {:?}; registered {:?}; bar {:?}; music {}",
                self.time(),
                g.name,
                seen,
                gg.boss().map(|(_, n)| n),
                gg.boss_bar().map(|(t, f)| (t, (f * 100.0).round())),
                cut(format!("{:?}", gg.music_sync()))
            );
        }
    }

    /// The seats of the guests that are in the game now (T08-121: a pack has more than one).
    fn guest_seats(&self) -> Vec<PlayerSlot> {
        self.guests
            .iter()
            .filter_map(|g| g.seat)
            .map(PlayerSlot)
            .collect()
    }

    /// T08-121: what each player holds: the weapons he owns (by index), the one in his hands, every ammunition that is
    /// not empty. A guest who joined late is looked at with it.
    fn kits_line(&mut self) -> String {
        let mut slots = vec![PlayerSlot(0)];
        slots.extend(self.guest_seats());
        let mut out = Vec::new();
        for slot in slots {
            let kit = if slot.0 == 0 {
                self.d.playing().and_then(|p| p.weapons.as_ref()).map(|w| {
                    let owned = w.owned();
                    (
                        (0..32u16)
                            .filter(|i| owned.contains(*i))
                            .collect::<Vec<_>>(),
                        w.current(),
                        ammo_of(w.ammo()),
                    )
                })
            } else {
                self.d.playing_mut().seat_weapons.of_mut(slot).map(|w| {
                    let owned = w.owned();
                    (
                        (0..32u16)
                            .filter(|i| owned.contains(*i))
                            .collect::<Vec<_>>(),
                        w.current(),
                        ammo_of(w.ammo()),
                    )
                })
            };
            out.push(format!("{}: {kit:?}", slot.0));
        }
        format!("KIT {}", out.join(" | "))
    }

    /// What the tool does at the change of the fight it was asked to.
    fn act(&mut self, stage: Stage, w: &mut Watch) {
        match stage {
            Stage::Fight => {}
            Stage::Join => self.join(super::PACK[self.asks.pack.max(1) - 1]),
            Stage::GuestDies => {
                self.mend_guest = false;
                // T08-121: every guest of a pack.
                for seat in self.guest_seats() {
                    self.d
                        .playing_mut()
                        .session
                        .as_seat(seat, |s| s.hurt_by_world(KILL_SENTINEL));
                }
            }
            Stage::HostDies => {
                self.d.playing_mut().session.hurt_by_world(KILL_SENTINEL);
            }
            Stage::BothDie => {
                self.mend_guest = false;
                for seat in self.guest_seats() {
                    self.d
                        .playing_mut()
                        .session
                        .as_seat(seat, |s| s.hurt_by_world(KILL_SENTINEL));
                }
                self.d.playing_mut().session.hurt_by_world(KILL_SENTINEL);
            }
            Stage::HostOut | Stage::GuestOut | Stage::Wipe => {
                // Every life but the last is spent, then the death that has none left to buy.
                let host = stage != Stage::GuestOut;
                let guest = stage != Stage::HostOut;
                if guest {
                    self.mend_guest = false;
                    for seat in self.guest_seats() {
                        self.d.playing_mut().session.as_seat(seat, |s| {
                            let max = s.game_mode().rules().max_lives();
                            for _ in 0..max {
                                s.game_mode_mut().on_player_death();
                            }
                            s.hurt_by_world(KILL_SENTINEL);
                        });
                    }
                }
                if host {
                    let s = &mut self.d.playing_mut().session;
                    let max = s.game_mode().rules().max_lives();
                    for _ in 0..max {
                        s.game_mode_mut().on_player_death();
                    }
                    s.hurt_by_world(KILL_SENTINEL);
                }
            }
            Stage::Hit => {
                if let Some((id, at, before, ..)) = boss_view(&self.d).map(|b| (b.0, b.1, b.2, b.5))
                {
                    let after = hit_boss(&mut self.d, id, at, 10.0);
                    eprintln!(
                        "HIT t={:.1}: a hit of 10 took the boss from {before} to {after} (alone it would be 10)",
                        self.time()
                    );
                }
            }
            Stage::GuestLeaves => {
                if let Some(mut g) = self.guests.pop() {
                    g.rt.disconnect();
                    for _ in 0..3 {
                        g.rt.frame(
                            &mut g.s,
                            &NetInput::default(),
                            STEP,
                            self.clock.load(Ordering::Relaxed),
                        );
                    }
                }
            }
        }
        let _ = w;
    }
}

#[test]
#[ignore = "T08-117: data-gated, minutes, run by hand with SS2_DUO"]
fn two_players_in_every_boss_fight() {
    let Ok(asked) = std::env::var("SS2_DUO") else {
        return;
    };
    let _ = ss2_testkit::require_game_data!();
    ss2_core::logging::init_for_tests();
    let asked = asked.to_ascii_lowercase();
    let stage_name = env("SS2_DUO_STAGE").unwrap_or_else(|| "fight".into());
    let Some(stage) = Stage::named(&stage_name) else {
        eprintln!("no stage {stage_name}");
        return;
    };
    let word = env("SS2_GUEST_LINK").unwrap_or_default();
    let link = link_by(&word);
    let asks = Arc::new(Asks {
        link,
        bursts: bursts_by(&word),
        guest_does: false,
        most: 600.0,
        late: 0.0,
        dies: 0.0,
        all: std::env::var_os("SS2_GUEST_ALL").is_some(),
        lives: 6.0,
        pack: env("SS2_GUEST_PACK")
            .and_then(|v| v.parse().ok())
            .unwrap_or(1),
        dies_all: false,
        bad_last: false,
    });
    for (name, level) in BOSSES {
        if asked != "all"
            && !asked
                .split(',')
                .any(|a| name.contains(a.trim()) || level.contains(a.trim()))
        {
            continue;
        }
        eprintln!("======== {name} ({level}), stage {stage_name}");
        let nth: Vec<usize> = match env("SS2_DUO_NTH") {
            Some(list) => list
                .split(',')
                .filter_map(|n| n.trim().parse().ok())
                .collect(),
            None => vec![0],
        };
        for n in nth {
            if let Some(e) = play(level, stage, n, &asks) {
                eprintln!(
                    "RESULT {level} {stage:?}@{n}: boss died at {:?} s, level left at {:?} s, {} changes",
                    e.died, e.left, e.marks
                );
            }
        }
    }
}

impl Run {
    /// The enemies of the wave that are alive now.
    fn wave_alive(&self) -> usize {
        self.g()
            .alive_puppets()
            .filter(|p| p.present())
            .filter(|p| p.alignment == ss2_game::entities::Alignment::Evil && !p.passive)
            .count()
    }

    /// Makes enemies at the level's spawners until `n` are alive (a made-up wave of the level's own kinds, a stand-in
    /// for the scripts that raise one).
    fn top_up_wave(&mut self, n: usize) {
        if self.wave_alive() >= n {
            return;
        }
        let ids: Vec<EntityId> = self.g().spawner_ids().collect();
        for id in ids {
            for _ in 0..6 {
                let session = &mut self.d.playing_mut().session;
                if session
                    .gameplay_mut()
                    .trigger_spawner_spawn_one(id)
                    .is_none()
                {
                    break;
                }
            }
            if self.wave_alive() >= n {
                return;
            }
        }
    }

    /// Where the thick of the wave is: the enemy with most others within 40 m.
    fn wave_heart(&self) -> Option<Vec3> {
        let at: Vec<Vec3> = self
            .g()
            .alive_puppets()
            .filter(|p| p.present())
            .filter(|p| p.alignment == ss2_game::entities::Alignment::Evil && !p.passive)
            .map(|p| p.position)
            .collect();
        at.iter()
            .copied()
            .max_by_key(|a| at.iter().filter(|b| a.distance(**b) < 40.0).count())
    }
}

/// T08-117: a wave of `SS2_WAVE_N` (100) enemies or more alive at once around two players who stand in the thick of it,
/// as the guest sees it: bytes a second, how far behind, what the host leaves out of his snapshots, what he lacks.
/// `SS2_WAVE` names the levels (commas), `SS2_WAVE_SECONDS` how long the wave stands (60), `SS2_GUEST_LINK` the link.
#[test]
#[ignore = "T08-117: data-gated, minutes, run by hand with SS2_WAVE"]
fn a_big_wave_for_two_players() {
    let Ok(levels) = std::env::var("SS2_WAVE") else {
        return;
    };
    let _ = ss2_testkit::require_game_data!();
    ss2_core::logging::init_for_tests();
    let number = |key: &str, or: f32| env(key).and_then(|v| v.parse().ok()).unwrap_or(or);
    let n = number("SS2_WAVE_N", 100.0) as usize;
    let stand = number("SS2_WAVE_SECONDS", 60.0);
    let asks = Arc::new(Asks {
        link: link_by(&env("SS2_GUEST_LINK").unwrap_or_default()),
        bursts: bursts_by(&env("SS2_GUEST_LINK").unwrap_or_default()),
        guest_does: false,
        most: 3600.0,
        late: 0.0,
        dies: 0.0,
        all: false,
        // The tool takes nobody away.
        lives: 1.0e9,
        pack: number("SS2_GUEST_PACK", 1.0) as usize,
        dies_all: false,
        bad_last: env("SS2_GUEST_BAD_LAST").is_some(),
    });
    if let Some(n) = env("SS2_GUEST_MAXP").and_then(|v| v.parse::<u8>().ok()) {
        crate::coop_net::set_max_players(n);
    }
    for level in levels.split(',') {
        eprintln!("======== wave of {n} in {level}");
        let Some(mut run) = Run::start_with(level, None, asks.clone(), |_| {}) else {
            continue;
        };
        // T08-121: `SS2_WAVE_LATE=<s>`: the last guest of the pack comes that many seconds after the wave is up.
        let late_after = env("SS2_WAVE_LATE").and_then(|v| v.parse::<f32>().ok());
        let team = asks.pack.max(1);
        for name in super::PACK
            .iter()
            .take(if late_after.is_some() { team - 1 } else { team })
        {
            run.join(name);
        }
        let mut joined_at: Option<f32> = None;
        let mut late_seen = [false; 3];
        let mut step = 0u64;
        let mut reached: Option<f32> = None;
        let mut next_line = 0.0;
        let mut worst_bytes = 0u64;
        let started = Instant::now();
        // T08-118: one thing followed from end to end, snapshot by snapshot: its host id.
        let watch = env("SS2_WAVE_WATCH").and_then(|v| v.parse::<u64>().ok());
        let mut watching = false;
        let mut last_trace = String::new();
        let mut trace_lines = 0u32;
        while run.d.on_level() {
            let Some(now) = run.before_frame() else {
                break;
            };
            let t = run.time();
            if step.is_multiple_of(8) {
                run.top_up_wave(n);
                let (h, a) = (ss2_game::player::MAX_HEALTH, ss2_game::player::MAX_ARMOR);
                let session = &mut run.d.playing_mut().session;
                session.set_vitals(h, a);
                for seat in 1..=asks.pack.max(1) as u8 {
                    if session
                        .player_info(PlayerSlot(seat))
                        .is_some_and(|p| p.alive)
                    {
                        session.as_seat(PlayerSlot(seat), |s| s.set_vitals(h, a));
                    }
                }
            }
            if reached.is_none() && run.wave_alive() >= n {
                reached = Some(t);
            }
            if let (Some(after), Some(r)) = (late_after, reached)
                && joined_at.is_none()
                && t >= r + after
            {
                joined_at = Some(t);
                run.join(super::PACK[team - 1]);
                eprintln!(
                    "WAVE LATE t={t:.1}: {} joins, {} enemies alive",
                    super::PACK[team - 1],
                    run.wave_alive()
                );
            }
            if let Some(j) = joined_at {
                for (i, after) in [1.0, 5.0, 15.0].into_iter().enumerate() {
                    if !late_seen[i] && t >= j + after {
                        late_seen[i] = true;
                        let seat = PlayerSlot(team as u8);
                        let info = run.d.session().player_info(seat);
                        let near = info.as_ref().map(|p| {
                            run.g()
                                .alive_puppets()
                                .filter(|e| {
                                    e.params_path
                                        .as_deref()
                                        .is_some_and(|s| !s.contains("Player"))
                                })
                                .map(|e| e.position.distance(p.feet))
                                .fold(f32::MAX, f32::min)
                        });
                        let kit = run.kits_line();
                        eprintln!(
                            "WAVE LATE t={t:.1} (+{after} s): seat {} {:?} nearest enemy {near:?} m; {kit}",
                            seat.0,
                            info.map(|p| (p.alive, p.health, p.armor, p.feet, p.held_weapon))
                        );
                    }
                }
            }
            if reached.is_some()
                && step.is_multiple_of(150)
                && let Some(heart) = run.wave_heart()
            {
                run.d.teleport(heart + Vec3::Y * 0.1);
                for seat in 1..=asks.pack.max(1) as u8 {
                    // The late guest is left where the game put him for his first seconds.
                    let late = usize::from(seat) == team
                        && late_after.is_some()
                        && joined_at.is_none_or(|j| t < j + 16.0);
                    if late {
                        continue;
                    }
                    run.d.playing_mut().session.as_seat(PlayerSlot(seat), |s| {
                        s.teleport(heart + Vec3::new(3.0 * f32::from(seat), 0.1, 0.0));
                    });
                }
            }
            let began = Instant::now();
            let ok = run.d.frame();
            run.note_cost(began.elapsed());
            run.after_frame(now, ok);
            step += 1;
            if step.is_multiple_of(EVERY) {
                run.look();
            }
            if t >= next_line {
                next_line = t + 5.0;
                let host_n = run.g().alive_puppets().count();
                for g in &run.guests {
                    let stats = g.rt.link().endpoint().stats();
                    worst_bytes = worst_bytes.max(stats.bytes_in_per_sec);
                    let budget = g
                        .seat
                        .and_then(|s| run.d.session().coop_budget_stats(PlayerSlot(s)));
                    eprintln!(
                        "WAVE t={t:.0}: wave alive {}, host puppets {host_n}, guest has {}, {} B/s in, {} ms interpolation, last snapshot {:?}",
                        run.wave_alive(),
                        g.s.gameplay().alive_puppets().count(),
                        stats.bytes_in_per_sec,
                        stats.interpolation_delay_us / 1000,
                        budget
                    );
                }
            }
            if let Some(h) = watch {
                if !watching && let Some(seat) = run.guests.first().and_then(|g| g.seat) {
                    run.d
                        .session()
                        .coop_watch(PlayerSlot(seat), Some(EntityId::from_u64(h)));
                    watching = true;
                }
                if watching {
                    let line = run.trace_line(h);
                    let key = line.split(" | ").skip(1).collect::<Vec<_>>().join(" | ");
                    if key != last_trace || step.is_multiple_of(60) {
                        if trace_lines < 3000 {
                            eprintln!("TRACE t={t:.2} {line}");
                            trace_lines += 1;
                        }
                        last_trace = key;
                    }
                }
            }
            if !ok || reached.is_some_and(|r| t > r + stand) || t > 600.0 {
                break;
            }
        }
        eprintln!(
            "WAVE END {level}: reached {n} at {reached:?}, wall {:.0} s, most bytes a second to the guest {worst_bytes}",
            started.elapsed().as_secs_f32()
        );
        for i in 0..run.guests.len() {
            let g = &run.guests[i];
            run.report(g, "wave");
        }
        for (n, c) in &mut run.costs {
            eprintln!(
                "WAVE COST {level} with {n} guests: frame us {}; snapshots to all guests us {}; game step per tick us {}",
                super::spread_of(&mut c.frames),
                super::spread_of(&mut c.sends),
                super::spread_of(&mut c.steps)
            );
        }
    }
}
