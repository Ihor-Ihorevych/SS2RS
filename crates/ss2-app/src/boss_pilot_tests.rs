//! T09-877, data-gated like [`super`]: a pilot for the Transformer's arena (`6_5_bossarena`). It plays through the
//! app's own input only: key presses (the bindings of the profile), mouse movement in device units, the use key and
//! the fire keys. It does not teleport, is not topped up and its helicopter is not mended; it sees what a person
//! sees (the boss, the shots in the air, the pickups, the craft's own health and rockets).
//!
//! Three styles (`SS2_BOSSES_PILOT`): `strafe` (moves sideways and up and down all the time, keeps its range),
//! `cover` (hides behind the level's buildings, comes out to shoot and goes back) and `clumsy` (strafes, but sees
//! the world 0.4 s late and aims 3 degrees off). `SS2_BOSSES_SEED` picks the pilot's dice, `SS2_BOSSES_MG=1` also
//! holds the machine gun's key (the secondary fire) while the boss is in the sights.

use super::*;
use ss2_core::math::Vec3;
use ss2_platform_api::{Binding, InputEvent};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};

/// Which try of a row of fights this is (it moves the seed on).
pub(super) static TRY: AtomicU32 = AtomicU32::new(0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Style {
    Strafe,
    Cover,
    Clumsy,
}

impl Style {
    pub(super) fn named(name: &str) -> Option<Self> {
        match name {
            "strafe" => Some(Self::Strafe),
            "cover" => Some(Self::Cover),
            "clumsy" => Some(Self::Clumsy),
            _ => None,
        }
    }
}

/// What the pilot is after.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Goal {
    /// A helicopter to walk to, or none yet.
    Board,
    /// The boss cannot be hurt: keep clear of him.
    Wait,
    /// Rockets in the craft and the boss can be hurt.
    Attack,
    /// No rockets: the nearest pickup.
    Resupply,
}

/// Cover style: hiding or peeking.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Hide {
    Hiding,
    Peeking,
}

pub(super) struct Pilot {
    pub(super) style: Style,
    rng: u64,
    /// Radians the view turns for one unit of the mouse, as measured: (yaw, pitch).
    sens: Option<(f32, f32)>,
    /// The view before the calibration movement was sent.
    calib: Option<(f32, f32)>,
    held: BTreeSet<&'static str>,
    /// What the pilot saw of the boss: (time, where, how fast).
    seen: VecDeque<(f32, Vec3, Vec3)>,
    strafe: f32,
    strafe_until: f32,
    lift: f32,
    lift_until: f32,
    /// The distance it keeps from the boss.
    range: f32,
    /// How far it is off the target when it aims, radians: (yaw, pitch), drawn anew now and then.
    aim_off: (f32, f32),
    aim_off_until: f32,
    hide: Hide,
    hide_until: f32,
    spot: Option<Vec3>,
    /// A shot that comes: which way to go to get out of its way, until when.
    dodge: Option<(Vec3, f32)>,
    last_use: f32,
    next_say: f32,
    dumped: bool,
    hoard: i64,
    hoard_done: bool,
    vel_ref: Option<(f32, Vec3)>,
    vel_est: Vec3,
    fly_stuck: Option<f32>,
    unstick_until: f32,
    unstick_way: Vec3,
    dodge_down: bool,
    craft_dumped: bool,
    trail: std::collections::VecDeque<String>,
    prev_boss: Option<Vec3>,
    trail_tick: u32,
    last_parts: Option<(Vec3, Vec<(Vec3, ss2_physics::query::Shape)>)>,
    dodges_boss: bool,
    pub(super) boss_dodges: u32,
    /// Where the craft and the boss last were, and the craft's health: for the line of its death.
    last_craft: Option<(Vec3, f32)>,
    last_boss: Option<(Vec3, String, f32)>,
    last_off: f32,
    stuck_since: Option<f32>,
    /// The pickup it is flying to.
    target: Option<Vec3>,
    last_position: Option<Vec3>,
    velocity: Vec3,
    last_ride_health: f32,
    last_ammo: Option<i64>,
    last_deaths: u32,
    last_boss_health: f32,
    last_time: f32,
    mg: bool,
    // What the fight cost.
    life: Life,
    lives: Vec<Life>,
    pub(super) rockets_hit: u32,
    pub(super) rockets_fired: u32,
    pub(super) pickups: u32,
    pub(super) hits_taken: BTreeMap<String, (u32, f32, f32)>,
    pub(super) walks: u32,
}

/// One helicopter's life.
#[derive(Clone, Debug, Default)]
struct Life {
    from: f32,
    fired: u32,
    hit: u32,
    picked: u32,
    ended: Option<(f32, f32, String)>,
}

fn wrap(angle: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    angle - tau * ((angle + std::f32::consts::PI) / tau).floor()
}

impl Pilot {
    pub(super) fn new(style: Style) -> Self {
        let seed: u64 = env("SS2_BOSSES_SEED")
            .and_then(|v| v.parse().ok())
            .unwrap_or(1)
            + u64::from(TRY.load(Ordering::Relaxed)) * 7919;
        Self {
            style,
            rng: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
            sens: None,
            calib: None,
            held: BTreeSet::new(),
            seen: VecDeque::new(),
            strafe: 1.0,
            strafe_until: 0.0,
            lift: 0.0,
            lift_until: 0.0,
            range: 150.0,
            aim_off: (0.0, 0.0),
            aim_off_until: 0.0,
            hide: Hide::Hiding,
            hide_until: 0.0,
            spot: None,
            dodge: None,
            last_use: -10.0,
            next_say: 0.0,
            dumped: false,
            hoard: env("SS2_BOSSES_HOARD")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            hoard_done: false,
            vel_ref: None,
            vel_est: Vec3::ZERO,
            fly_stuck: None,
            unstick_until: 0.0,
            unstick_way: Vec3::ZERO,
            dodge_down: false,
            craft_dumped: false,
            trail: std::collections::VecDeque::new(),
            prev_boss: None,
            trail_tick: 0,
            last_parts: None,
            dodges_boss: env("SS2_BOSSES_NODODGE").is_none(),
            boss_dodges: 0,
            last_craft: None,
            last_boss: None,
            last_off: 0.0,
            stuck_since: None,
            target: None,
            last_position: None,
            velocity: Vec3::ZERO,
            last_ride_health: 0.0,
            last_ammo: None,
            last_deaths: 0,
            last_boss_health: 0.0,
            last_time: 0.0,
            mg: env("SS2_BOSSES_MG").is_some(),
            life: Life::default(),
            lives: Vec::new(),
            rockets_hit: 0,
            rockets_fired: 0,
            pickups: 0,
            hits_taken: BTreeMap::new(),
            walks: 0,
        }
    }

    /// A number from 0 to 1.
    fn dice(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }

    fn between(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.dice()
    }

    /// How late the pilot sees the world.
    fn delay(&self) -> f32 {
        if self.style == Style::Clumsy {
            0.4
        } else {
            0.0
        }
    }

    /// A key of the profile's bindings, down or up (only when that is a change).
    fn press(&mut self, d: &mut Driver, action: &'static str, on: bool) {
        if self.held.contains(action) == on {
            return;
        }
        let Some(code) =
            d.a.controls
                .keys()
                .bindings(action)
                .iter()
                .find_map(|b| match b {
                    Binding::Key(key) => Some(*key),
                    _ => None,
                })
        else {
            return;
        };
        if on {
            self.held.insert(action);
        } else {
            self.held.remove(action);
        }
        d.key(code, on);
    }

    fn release_all(&mut self, d: &mut Driver) {
        for action in self.held.clone() {
            self.press(d, action, false);
        }
    }

    /// The view as the mouse sees it: (yaw, pitch), radians.
    fn view(d: &Driver) -> (f32, f32, Vec3) {
        let camera = d.session().rendered_camera(16.0 / 9.0);
        let f = camera.rotation * Vec3::NEG_Z;
        (
            (-f.x).atan2(-f.z),
            f.y.clamp(-1.0, 1.0).asin(),
            camera.position,
        )
    }

    /// Turn the view to `(yaw, pitch)` with the mouse; the first call measures what a unit of the mouse turns.
    fn turn_to(&mut self, d: &mut Driver, yaw: f32, pitch: f32) {
        let (now_yaw, now_pitch, _) = Self::view(d);
        if let Some((y0, p0)) = self.calib.take() {
            let (dy, dp) = (wrap(now_yaw - y0), now_pitch - p0);
            self.sens = Some((
                if dy.abs() > 1e-4 { dy / 100.0 } else { -0.003 },
                if dp.abs() > 1e-4 { dp / 100.0 } else { -0.003 },
            ));
        }
        let Some((sx, sy)) = self.sens else {
            self.calib = Some((now_yaw, now_pitch));
            run_script(
                &mut d.a,
                [InputEvent::MouseMotion {
                    dx: 100.0,
                    dy: 100.0,
                }
                .into()],
            );
            return;
        };
        let err = (wrap(yaw - now_yaw), pitch - now_pitch);
        // A hand does not move the mouse further than this in a frame.
        let limit = 40.0;
        let dx = (0.7 * err.0 / sx).clamp(-limit, limit);
        let dy = (0.7 * err.1 / sy).clamp(-limit, limit);
        if dx.abs() > 0.05 || dy.abs() > 0.05 {
            run_script(&mut d.a, [InputEvent::MouseMotion { dx, dy }.into()]);
        }
    }

    /// Turn to look at `point` from where the camera is.
    fn look_at(&mut self, d: &mut Driver, point: Vec3) {
        let (_, _, eye) = Self::view(d);
        let to = point - eye;
        if to.length() < 1.0 {
            return;
        }
        self.turn_to(
            d,
            (-to.x).atan2(-to.z),
            (to.y / to.length()).clamp(-1.0, 1.0).asin(),
        );
    }

    /// Keys that take the craft the way `world` (a direction in the level's plane, any length) with its front at
    /// `front`; the up and down keys for `up` (-1, 0, 1).
    fn fly_keys(&mut self, d: &mut Driver, world: Vec3, front: Vec3, up: f32) {
        let w = Vec3::new(world.x, 0.0, world.z);
        let f = Vec3::new(front.x, 0.0, front.z).normalize_or_zero();
        let right = Vec3::new(-f.z, 0.0, f.x);
        let (fwd, side) = if w.length() > 0.5 {
            let n = w.normalize();
            (n.dot(f), n.dot(right))
        } else {
            (0.0, 0.0)
        };
        let dead = 0.35;
        self.press(d, crate::controls::MOVE_FORWARD, fwd > dead);
        self.press(d, crate::controls::MOVE_BACKWARD, fwd < -dead);
        self.press(d, crate::controls::MOVE_RIGHT, side > dead);
        self.press(d, crate::controls::MOVE_LEFT, side < -dead);
        self.press(d, crate::controls::JUMP, up > 0.5);
        self.press(d, crate::controls::CROUCH, up < -0.5);
    }

    fn say(d: &Driver, w: &mut Watch, text: &str) {
        w.say(d, text);
    }

    /// One frame of the pilot (before the frame is run).
    pub(super) fn step(&mut self, d: &mut Driver, w: &mut Watch) {
        let now = d.time();
        let dt = (now - self.last_time).max(1.0 / 120.0);
        self.last_time = now;
        let deaths = d.session().deaths();
        if deaths != self.last_deaths {
            self.last_deaths = deaths;
            self.release_all(d);
            d.set_firing(false);
            self.set_alt(d, false);
            self.last_position = None;
            self.last_ammo = None;
            self.spot = None;
            self.dodge = None;
            self.hoard_done = false;
            let shots: Vec<String> = d
                .session()
                .projectiles()
                .views()
                .filter(|p| {
                    self.last_craft
                        .is_some_and(|(c, _)| p.position.distance(c) < 60.0)
                })
                .map(|p| {
                    format!(
                        "{:016x} {:.0} m/s at {:.0} m",
                        p.source.0,
                        p.velocity.length(),
                        self.last_craft.map_or(0.0, |(c, _)| p.position.distance(c))
                    )
                })
                .take(8)
                .collect();
            Self::say(
                d,
                w,
                &format!(
                    "PILOT the player died (death {deaths}); the craft was last at {:?} with health {:?}; the boss {:?}; his hull {:?}; shots near: {shots:?}",
                    self.last_craft.map(|(c, _)| c),
                    self.last_craft.map(|(_, h)| h),
                    self.last_boss,
                    d.session()
                        .gameplay()
                        .alive_puppets()
                        .find(|p| p.max_health >= 50_000.0)
                        .map(|p| (p.hull.radius, p.hull.bottom, p.hull.top, p.position))
                ),
            );
            let lines: Vec<String> = self.trail.drain(..).collect();
            for line in &lines {
                Self::say(d, w, &format!("PILOT trail {line}"));
            }
            // Which part of the boss was near the craft (as it was before the death put the world back).
            if let Some((craft, _)) = self.last_craft
                && let Some((at, parts)) = self.last_parts.as_ref()
            {
                let mut near: Vec<(f32, String)> = parts
                    .iter()
                    .map(|(c, shape)| {
                        let text = format!("{shape:?}");
                        let text = text
                            .split(", rotation")
                            .next()
                            .unwrap_or_default()
                            .to_string();
                        (c.distance(craft), format!("{:.0?} {text}", *c - *at))
                    })
                    .collect();
                near.sort_by(|a, b| a.0.total_cmp(&b.0));
                Self::say(
                    d,
                    w,
                    &format!(
                        "PILOT boss at {at:.0?} ({} parts), nearest to the craft: {:?}",
                        near.len(),
                        near.iter()
                            .take(4)
                            .map(|(dist, t)| format!("{dist:.1} m: {t}"))
                            .collect::<Vec<_>>()
                    ),
                );
            }
            if self.life.from > 0.0 || self.life.fired > 0 {
                let l = self.life.clone();
                Self::say(
                    d,
                    w,
                    &format!(
                        "PILOT life: {:.0} s from {:.0} s, rockets fired {} hit {} picked {}",
                        now - l.from,
                        l.from,
                        l.fired,
                        l.hit,
                        l.picked
                    ),
                );
                self.life = Life::default();
            }
        }
        let ride = d.session().riding();
        let boss = boss_view(d);
        // What the pilot has seen of the boss.
        if let Some((id, at, ..)) = &boss
            && let Some(p) = d.session().gameplay().puppet(*id)
        {
            // What a person sees: where he is and how he moves; a flier's own velocity field is not what he flies by.
            let aim = p.aim_point();
            match self.vel_ref {
                Some((t0, p0)) if now - t0 >= 0.15 => {
                    self.vel_est = (aim - p0) / (now - t0);
                    self.vel_ref = Some((now, aim));
                }
                Some(_) => {}
                None => self.vel_ref = Some((now, aim)),
            }
            let moved = self.vel_est;
            self.seen.push_back((now, aim, moved));
            let _ = at;
        }
        while self.seen.len() > 2 && self.seen[1].0 <= now - self.delay() {
            self.seen.pop_front();
        }
        match ride {
            None => self.step_on_foot(d, w, boss.as_ref()),
            Some(ride) => self.step_fly(d, w, ride, boss.as_ref(), dt),
        }
    }

    fn set_alt(&mut self, d: &mut Driver, on: bool) {
        let key = "alt_fire_button";
        if self.held.contains(key) == on {
            return;
        }
        if on {
            self.held.insert(key);
        } else {
            self.held.remove(key);
        }
        run_script(
            &mut d.a,
            [InputEvent::MouseButton {
                button: ss2_platform_api::MouseButton::Right,
                pressed: on,
            }
            .into()],
        );
    }

    /// Before there is a helicopter: stay where the player was put. Then walk to it and climb in.
    fn step_on_foot(&mut self, d: &mut Driver, w: &mut Watch, boss: Option<&BossView>) {
        let now = d.time();
        d.set_firing(false);
        let feet = d.session().feet();
        let heli = d
            .session()
            .gameplay()
            .alive_puppets()
            .filter(|p| {
                p.params_path
                    .as_deref()
                    .is_some_and(|s| s.contains("PlayerHelicopter"))
            })
            .map(|p| (p.entity, p.position))
            .max_by_key(|(e, _)| e.to_u64());
        if self.sens.is_none() || self.calib.is_some() {
            self.turn_to(d, 0.0, 0.0);
            return;
        }
        let boss_at = boss.map(|b| b.1);
        if !self.dumped
            && let Some(b) = boss
            && let Some(p) = d.session().gameplay().puppet(b.0)
            && let Some(brain) = p.brain.as_ref()
        {
            self.dumped = true;
            for name in [
                "FlyOver",
                "Fly_FireCannon",
                "FlyByLaser",
                "Rockets",
                "Laser",
                "Cannon",
            ] {
                let text = format!("{:?}", brain.attacks.shoot_named(name));
                Self::say(
                    d,
                    w,
                    &format!("PILOT attack {name}: {}", &text[..text.len().min(1200)]),
                );
                let text = format!("{:?}", brain.attacks.series_named(name));
                Self::say(
                    d,
                    w,
                    &format!("PILOT series {name}: {}", &text[..text.len().min(1500)]),
                );
            }
            let text = format!("{:?}", brain.attacks.run_over_named("RunOverFoe"));
            Self::say(d, w, &format!("PILOT run over: {text}"));
            Self::say(d, w, &format!("PILOT body {:?}, hull {:?}", p.body, p.hull));
        }
        if now >= self.next_say {
            self.next_say = now + 3.0;
            Self::say(
                d,
                w,
                &format!(
                    "PILOT on foot at {feet:.0?}, helicopter {:?}, boss {:?} ({:.0} m)",
                    heli.map(|(_, at)| at),
                    boss_at,
                    boss_at.map_or(0.0, |b| b.distance(feet))
                ),
            );
        }
        let Some((heli, at)) = heli else {
            // No helicopter yet: out of the boss's way, as anybody on foot.
            if let Some(b) = boss_at.filter(|b| b.distance(feet) < 90.0) {
                let away = feet - b;
                let target = feet + Vec3::new(away.x, 0.0, away.z).normalize_or_zero() * 50.0;
                self.look_at(d, target + Vec3::Y * 1.6);
                self.press(d, crate::controls::MOVE_FORWARD, true);
                self.press(d, crate::controls::SPRINT, true);
            } else {
                self.release_all(d);
            }
            return;
        };
        // Stand-in: the way from where the player starts to the helicopter (800 m of the arena, in his chapter's
        // doors and rubble) is not what is asked; once the helicopter is there and he is not near it, he is put
        // 6 m from it (after a death he comes back there on his own).
        if feet.distance(at) > 40.0 {
            let since = *self.stuck_since.get_or_insert(now);
            if now - since > 1.0 {
                let spot = at + Vec3::new(0.0, 1.0, 6.0);
                d.teleport(spot);
                self.stuck_since = None;
                Self::say(
                    d,
                    w,
                    &format!("PILOT (stand-in) put beside the helicopter at {spot:.0?}"),
                );
                return;
            }
        }
        // Look at it, walk up to it, press the use key where the game says it can be used.
        self.look_at(d, at + Vec3::Y * 1.0);
        self.press(d, crate::controls::SPRINT, true);
        if d.session().ride_to_enter() == Some(heli) {
            self.press(d, crate::controls::MOVE_FORWARD, false);
            if now - self.last_use > 1.5 {
                self.last_use = now;
                let key = d.use_key();
                d.key(key, true);
                d.frame();
                d.key(key, false);
                self.walks += 1;
                Self::say(
                    d,
                    w,
                    &format!("PILOT uses the helicopter at {:.0} m", feet.distance(at)),
                );
            }
        } else {
            self.press(d, crate::controls::MOVE_FORWARD, feet.distance(at) > 1.5);
        }
    }

    fn pickups(d: &Driver) -> Vec<Vec3> {
        d.session()
            .gameplay()
            .alive_items()
            .filter(|i| item_effect(i).starts_with("Key"))
            .map(|i| i.position)
            .collect()
    }

    fn step_fly(
        &mut self,
        d: &mut Driver,
        w: &mut Watch,
        ride: EntityId,
        boss: Option<&BossView>,
        dt: f32,
    ) {
        let now = d.time();
        let Some(me) = d.session().gameplay().puppet(ride) else {
            return;
        };
        let (position, health, max_health) = (me.position, me.health, me.max_health);
        let craft_text = (!self.craft_dumped).then(|| {
            format!(
                "PILOT craft hull {:?}, hit extent {:?}, body volumes {:?}",
                me.hull,
                me.hit_extent(),
                me.upright_volumes()
                    .iter()
                    .map(|(c, s)| format!(
                        "{c:.1?} {}",
                        format!("{s:?}")
                            .split(", rotation")
                            .next()
                            .unwrap_or_default()
                    ))
                    .collect::<Vec<_>>()
            )
        });
        let rotation = me.model_transform.to_scale_rotation_translation().1;
        let front = rotation * Vec3::NEG_Z;
        if let Some(text) = craft_text {
            self.craft_dumped = true;
            Self::say(d, w, &text);
        }
        let ammo = d.session().gameplay().ride_ammo(ride, 0);
        self.velocity = self
            .last_position
            .map_or(Vec3::ZERO, |p| (position - p) / dt.max(1e-3));
        self.last_position = Some(position);
        self.press(d, crate::controls::SPRINT, false);
        if self.sens.is_none() || self.calib.is_some() {
            self.turn_to(d, 0.0, 0.0);
            return;
        }
        // The craft's own life.
        if self.life.from == 0.0 {
            self.life = Life {
                from: now,
                ..Life::default()
            };
        }
        if let (Some(last), Some(now_ammo)) = (self.last_ammo, ammo) {
            if now_ammo < last {
                self.rockets_fired += (last - now_ammo) as u32;
                self.life.fired += (last - now_ammo) as u32;
                Self::say(
                    d,
                    w,
                    &format!(
                        "PILOT rocket {now_ammo} left: aim off {:.1} deg, craft speed {:.0}, boss {:.0} m",
                        self.last_off.to_degrees(),
                        self.velocity.length(),
                        boss.map_or(0.0, |b| b.1.distance(position))
                    ),
                );
            } else if now_ammo > last {
                self.pickups += 1;
                if self.hoard > 0 && now_ammo >= self.hoard {
                    self.hoard_done = true;
                }
                self.life.picked += 1;
                Self::say(
                    d,
                    w,
                    &format!("PILOT picked up rockets: {last} -> {now_ammo}"),
                );
            }
        }
        self.last_ammo = ammo;
        if let Some((_, _, bh, ..)) = boss {
            if self.last_boss_health - bh >= 1000.0 && self.last_boss_health > 0.0 {
                self.rockets_hit += 1;
                self.life.hit += 1;
            }
            self.last_boss_health = *bh;
        }
        // What hurt the craft.
        if health < self.last_ride_health - 0.5 {
            let (cause, dist) = self.cause(d, position, boss);
            let e = self
                .hits_taken
                .entry(cause.clone())
                .or_insert((0, 0.0, 0.0));
            e.0 += 1;
            e.1 += self.last_ride_health - health;
            e.2 += dist;
            if e.0 <= 4 {
                Self::say(
                    d,
                    w,
                    &format!(
                        "PILOT craft hit for {:.0} (health {:.0}) by {cause} at {dist:.0} m",
                        self.last_ride_health - health,
                        health
                    ),
                );
            }
            if health <= 0.5 {
                self.life.ended = Some((now, dist, cause));
            }
        }
        self.last_ride_health = health;
        self.last_craft = Some((position, health));
        self.last_boss =
            boss.map(|b| (b.1, b.7.clone().unwrap_or_default(), b.1.distance(position)));
        if let Some(b) = boss {
            let boss_speed = self
                .prev_boss
                .map_or(Vec3::ZERO, |p| (b.1 - p) / dt.max(1e-3));
            self.prev_boss = Some(b.1);
            if b.1.distance(position) < 120.0 {
                let line = format!(
                    "t {now:.2} craft {position:.0?} v {:.0?} dodge {} down {} keys {:?}; boss {:.0?} v {boss_speed:.0?} {:?} rel {:.0?} dist {:.0}",
                    self.velocity,
                    self.dodge.is_some(),
                    self.dodge_down,
                    self.held,
                    b.1,
                    b.7,
                    position - b.1,
                    b.1.distance(position)
                );
                self.trail_tick += 1;
                if self.trail_tick.is_multiple_of(6) {
                    if self.trail.len() >= 30 {
                        self.trail.pop_front();
                    }
                    self.trail.push_back(line);
                }
            }
        }
        if let Some(b) = boss
            && let Some(p) = d.session().gameplay().puppet(b.0)
        {
            self.last_parts = Some((p.position, p.hit_volumes()));
        }
        if d.session().gameplay().puppet(ride).is_none() {
            return;
        }
        let _ = max_health;
        // What is wanted.
        let delayed = self.seen.front().copied();
        let boss_alive = boss.is_some_and(|b| b.4);
        let vulnerable = boss.is_some_and(|b| b.4 && !b.5);
        let pickups = Self::pickups(d);
        let goal = if boss.is_none() || !boss_alive {
            Goal::Wait
        } else if ammo == Some(0)
            || (self.hoard > 0
                && ammo.is_some_and(|a| a < self.hoard)
                && !pickups.is_empty()
                && !self.hoard_done
                && boss.is_some_and(|b| b.1.distance(position) > 120.0))
        {
            Goal::Resupply
        } else if !vulnerable {
            Goal::Wait
        } else {
            Goal::Attack
        };
        let Some((_, boss_at, boss_velocity)) = delayed else {
            self.release_all(d);
            return;
        };
        let to_boss = boss_at - position;
        let flat = Vec3::new(to_boss.x, 0.0, to_boss.z);
        let distance = to_boss.length();
        // Dodging: a shot in the air that comes at the craft.
        if now >= self.dodge.map_or(0.0, |(_, t)| t) {
            self.dodge = None;
            let me = position;
            let near = d
                .session()
                .projectiles()
                .views()
                .filter(|p| {
                    let rel = me - p.position;
                    let speed = p.velocity.length();
                    speed > 5.0
                        && rel.length() < 12.0 * speed.clamp(30.0, 60.0) / 3.0
                        && rel.length() > 8.0
                        && p.velocity.dot(rel) > 0.0
                        // Not one of its own rockets, which leave from it.
                        && p.age > 0.0
                        && p.velocity.normalize().dot(rel.normalize()) > 0.9
                })
                .min_by(|a, b| {
                    (me - a.position)
                        .length()
                        .total_cmp(&(me - b.position).length())
                })
                .map(|p| (p.velocity, p.position));
            if let Some((v, at)) = near {
                // Sideways of its line: away from where it passes.
                let side = Vec3::new(-v.z, 0.0, v.x).normalize_or_zero();
                let off = (me - at).dot(side);
                let sign = if off.abs() < 1.0 {
                    if self.dice() < 0.5 { 1.0 } else { -1.0 }
                } else {
                    off.signum()
                };
                self.dodge = Some((side * sign, now + 0.8));
                self.dodge_down = false;
            }
        }
        // Dodging the boss himself: he flies at the craft, fast; a pilot sees him come and gets out of his line.
        if self.dodge.is_none() && boss_alive && self.dodges_boss {
            let rel = position - boss_at;
            let closing = boss_velocity.dot(rel.normalize_or_zero());
            if closing > 20.0 && rel.length() < 230.0 {
                let side = Vec3::new(-rel.z, 0.0, rel.x).normalize_or_zero();
                let along = self.velocity.dot(side);
                let sign = if along.abs() > 3.0 {
                    along.signum()
                } else if self.dice() < 0.5 {
                    1.0
                } else {
                    -1.0
                };
                self.dodge = Some((side * sign, now + 1.3));
                self.boss_dodges += 1;
                // His body reaches from 4 m above his position to 25 m above it: a craft that drops under it is out of it.
                self.dodge_down = position.y > 28.0;
            }
        }
        // Strafe and lift dice.
        if now >= self.strafe_until {
            let (lo, hi) = if self.style == Style::Clumsy {
                (1.0, 2.2)
            } else {
                (0.5, 1.4)
            };
            self.strafe = if self.dice() < 0.5 { 1.0 } else { -1.0 };
            self.strafe_until = now + self.between(lo, hi);
        }
        if now >= self.lift_until {
            self.lift = [-1.0, 0.0, 1.0][(self.dice() * 3.0) as usize % 3];
            self.lift_until = now + self.between(0.8, 2.0);
        }
        let mut goto = Vec3::ZERO;
        let mut up = 0.0;
        let mut want_look: Option<Vec3> = Some(boss_at);
        match goal {
            Goal::Board => {}
            Goal::Wait | Goal::Attack | Goal::Resupply
                if goal == Goal::Resupply && !pickups.is_empty() =>
            {
                // To the nearest pickup (and look where it goes).
                // The one it is going to, while it is still there; else the nearest.
                let kept = self
                    .target
                    .filter(|t| pickups.iter().any(|p| p.distance(*t) < 2.0));
                let nearest = kept.unwrap_or_else(|| {
                    pickups
                        .iter()
                        .copied()
                        .min_by(|a, b| {
                            // The nearest, but not one the boss hangs over.
                            let cost = |p: &Vec3| {
                                let near = if boss_alive && p.distance(boss_at) < 150.0 {
                                    400.0
                                } else {
                                    0.0
                                };
                                p.distance(position) + near
                            };
                            cost(a).total_cmp(&cost(b))
                        })
                        .unwrap_or(position)
                });
                self.target = Some(nearest);
                let to = nearest - position;
                goto = Vec3::new(to.x, 0.0, to.z);
                // Not through the boss: where the straight way passes within 100 m of him (flat), the craft bends
                // away from him as a person flies round (T09-877).
                if boss_alive {
                    let line = Vec3::new(to.x, 0.0, to.z);
                    let length = line.length().max(1.0);
                    let heading = line / length;
                    let from_me = Vec3::new(boss_at.x - position.x, 0.0, boss_at.z - position.z);
                    let along = from_me.dot(heading).clamp(0.0, length);
                    let closest = position + heading * along;
                    let off = Vec3::new(closest.x - boss_at.x, 0.0, closest.z - boss_at.z);
                    if off.length() < 100.0 {
                        let side = Vec3::new(-heading.z, 0.0, heading.x);
                        let away = if off.length() > 1.0 {
                            off.normalize()
                        } else {
                            side
                        };
                        goto = heading + away * 2.5;
                    }
                }
                up = if to.y > 4.0 {
                    1.0
                } else if to.y < -4.0 {
                    -1.0
                } else {
                    0.0
                };
                want_look = Some(nearest);
            }
            _ => {
                let toward = flat.normalize_or_zero();
                let side = Vec3::new(-toward.z, 0.0, toward.x);
                let range = if goal == Goal::Attack {
                    self.range
                } else {
                    220.0
                };
                let radial = if distance > range + 25.0 {
                    1.0
                } else if distance < range - 25.0 {
                    -1.0
                } else {
                    0.0
                };
                goto = toward * radial + side * self.strafe;
                // The height of the boss's chest, give or take.
                let want_y = boss_at.y + 10.0 * self.lift;
                up = if want_y - position.y > 8.0 {
                    1.0
                } else if want_y - position.y < -8.0 {
                    -1.0
                } else {
                    self.lift
                };
                if self.style == Style::Cover {
                    self.cover_goto(d, position, boss_at, goal, &mut goto, &mut up, now);
                }
            }
        }
        if let Some((side, _)) = self.dodge {
            goto = side * 2.0;
            up = if self.dodge_down {
                -1.0
            } else if self.lift == 0.0 {
                1.0
            } else {
                self.lift
            };
        }
        // Not down into the ground: the arena's floor is at about 8 m, the craft's centre rides 4 m over its feet.
        if up < 0.0 && position.y < 22.0 && !(goal == Goal::Resupply && self.target.is_some()) {
            up = 0.0;
        }
        if up < 0.0 && position.y < 13.0 {
            up = 0.0;
        }
        // Held against a wall or a roof by what it flies into: up and over, as a person would.
        if self.velocity.length() < 4.0 && (goto.length() > 0.1 || up != 0.0) && goal != Goal::Board
        {
            let since = *self.fly_stuck.get_or_insert(now);
            if now - since > 1.5 {
                self.fly_stuck = None;
                self.unstick_until = now + 2.5;
                self.unstick_way = Vec3::new(self.between(-1.0, 1.0), 0.0, self.between(-1.0, 1.0))
                    .normalize_or_zero();
            }
        } else {
            self.fly_stuck = None;
        }
        if now < self.unstick_until {
            goto = self.unstick_way * 2.0;
            up = 1.0;
        }
        // Not above the height the script allows.
        if let Some(top) = d.session().gameplay().max_altitude(ride)
            && position.y > top - 5.0
            && up > 0.0
        {
            up = 0.0;
        }
        self.fly_keys(d, goto, front, up);
        if now >= self.next_say {
            self.next_say = now + 2.0;
            Self::say(
                d,
                w,
                &format!(
                    "PILOT flying {goal:?} at {position:.0?} speed {:.0} health {health:.0} rockets {ammo:?}, boss {:.0} m away, keys {:?}, pickups {:?}",
                    self.velocity.length(),
                    distance,
                    self.held,
                    pickups
                        .iter()
                        .map(|p| format!("{p:.0?}"))
                        .collect::<Vec<_>>()
                ),
            );
        }
        // The view: at what is to be shot (with the lead and the pilot's own error), or at where it goes.
        let mut firing = false;
        if let Some(look) = want_look {
            if goal == Goal::Attack {
                if now >= self.aim_off_until {
                    let degrees: f32 = if self.style == Style::Clumsy {
                        3.0
                    } else {
                        0.0
                    };
                    let a = self.between(-1.0, 1.0) * degrees.to_radians();
                    let b = self.between(-1.0, 1.0) * degrees.to_radians();
                    self.aim_off = (a, b);
                    self.aim_off_until = now + 0.5;
                }
                let speed = 200.0;
                let lead = look + boss_velocity * (distance / speed);
                let (_, _, eye) = Self::view(d);
                let to = lead - eye;
                let (yaw, pitch) = (
                    (-to.x).atan2(-to.z) + self.aim_off.0,
                    (to.y / to.length().max(1.0)).clamp(-1.0, 1.0).asin() + self.aim_off.1,
                );
                self.turn_to(d, yaw, pitch);
                let (vy, vp, _) = Self::view(d);
                let off = (wrap(vy - ((-to.x).atan2(-to.z))).abs())
                    .max((vp - (to.y / to.length().max(1.0)).clamp(-1.0, 1.0).asin()).abs());
                self.last_off = off;
                let tolerance = if self.style == Style::Clumsy {
                    6.0
                } else {
                    2.5
                };
                let in_the_open = d.can_shoot_from(position, boss_at);
                firing = off.to_degrees() < tolerance && distance < 450.0 && in_the_open;
            } else {
                self.look_at(d, look);
            }
        }
        d.set_firing(firing);
        self.set_alt(d, firing && self.mg);
        let _ = Hide::Hiding;
    }

    /// Cover style: stay behind something, come out to shoot.
    #[allow(clippy::too_many_arguments)]
    fn cover_goto(
        &mut self,
        d: &mut Driver,
        position: Vec3,
        boss_at: Vec3,
        goal: Goal,
        goto: &mut Vec3,
        up: &mut f32,
        now: f32,
    ) {
        if goal != Goal::Attack {
            return;
        }
        if now >= self.hide_until {
            self.hide = if self.hide == Hide::Hiding {
                Hide::Peeking
            } else {
                Hide::Hiding
            };
            self.hide_until = now
                + if self.hide == Hide::Hiding {
                    self.between(2.0, 4.0)
                } else {
                    self.between(2.5, 3.5)
                };
            self.spot = None;
        }
        let hiding = self.hide == Hide::Hiding;
        // A place for it: out of the boss's sight to hide, in it to peek, near where the craft is.
        let ok = |d: &Driver, s: Vec3| {
            let open = d.can_shoot_from(s, boss_at);
            open != hiding
        };
        if self.spot.is_none_or(|s| !ok(d, s)) {
            let mut found = None;
            for _ in 0..40 {
                let r = self.between(30.0, 110.0);
                let a = self.between(0.0, std::f32::consts::TAU);
                let y = self.between(10.0, 70.0);
                let s = Vec3::new(
                    position.x + a.cos() * r,
                    boss_at.y.min(position.y) + y - 10.0,
                    position.z + a.sin() * r,
                );
                if s.distance(boss_at) > 90.0 && s.distance(boss_at) < 330.0 && ok(d, s) {
                    found = Some(s);
                    break;
                }
            }
            self.spot = found;
        }
        if let Some(s) = self.spot {
            let to = s - position;
            *goto = Vec3::new(to.x, 0.0, to.z);
            *up = if to.y > 5.0 {
                1.0
            } else if to.y < -5.0 {
                -1.0
            } else {
                0.0
            };
        }
    }

    /// What most likely hit the craft: a shot near it, else the boss's own body or blast; and how far the boss is.
    fn cause(&self, d: &Driver, position: Vec3, boss: Option<&BossView>) -> (String, f32) {
        let boss_distance = boss.map_or(0.0, |b| b.1.distance(position));
        let mut near: Option<(u64, f32)> = None;
        for p in d.session().projectiles().views() {
            let dist = p.position.distance(position);
            if dist < 30.0 && near.is_none_or(|(_, best)| dist < best) {
                near = Some((p.source.0, dist));
            }
        }
        if let Some((source, _)) = near {
            return (format!("shot {source:016x}"), boss_distance);
        }
        let anim = boss.and_then(|b| b.7.clone()).unwrap_or_else(|| "-".into());
        (format!("boss ({anim})"), boss_distance)
    }

    /// The pilot's own count, for the end of a fight.
    pub(super) fn sum_up(&mut self, d: &Driver, w: &mut Watch) {
        if self.life.ended.is_none() && self.life.from > 0.0 {
            self.lives.push(self.life.clone());
        }
        Self::say(
            d,
            w,
            &format!(
                "PILOT style {:?}: rockets fired {} hit {} (missed {}), pickups {}, dodges of the boss {}, craft hits {:?}",
                self.style,
                self.rockets_fired,
                self.rockets_hit,
                self.rockets_fired.saturating_sub(self.rockets_hit),
                self.pickups,
                self.boss_dodges,
                self.hits_taken
            ),
        );
    }
}
