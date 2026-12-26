//! The reckless player in a co-op game (roadmap T12-028): the host is the reckless player of `reckless_tests` in a
//! hosted game, and the guests of the guest tool play as he does: they run, jump, shoot, change weapons, press
//! everything, die, come and go in the middle of a level, and the host changes the level while one of them is dead, or
//! leaves at once with them. A guest is a second game of the level on the real client loop over the in-memory link
//! (`campaign_guest_tests`); his keys are what a client sends (`NetInput`): the view, the movement, the held and pressed
//! keys and the weapon. When the host moves on to another level the guests of the level before are gone and new ones
//! join (the follow of the client app's own load is not played here). How to start it: `docs/SCENARIOS.md`.

use super::super::reckless::{Beside, Reckless};
use super::super::sweep::Stream;
use super::duo::{Aim, Play};
use super::*;
use ss2_game::coop::{held, pressed};
use std::sync::atomic::Ordering;

/// The most guests at once.
const MOST: usize = 3;

/// The guests of a reckless host.
struct Rig {
    /// The run of the guest tool: its own driver is a spare one, the host's is swapped in when it is wanted.
    run: Run,
    all: Vec<String>,
    rng: Stream,
    /// Frames the host has run.
    frames: u64,
    /// When the host changes the level because a guest died (frame).
    change_at: Option<u64>,
    joined: u32,
    left: u32,
    killed: u32,
    changes: u32,
    levels: u32,
    /// The most guests that were seated at once.
    most: usize,
}

impl Rig {
    /// `f` with the host's driver in the run.
    fn with<R>(&mut self, d: &mut Driver, f: impl FnOnce(&mut Run) -> R) -> R {
        std::mem::swap(&mut self.run.d, d);
        let out = f(&mut self.run);
        std::mem::swap(&mut self.run.d, d);
        out
    }

    /// A guest sends goodbye and is gone.
    fn say_goodbye(&mut self, mut g: Guest) {
        g.rt.disconnect();
        let now = self.run.clock.load(Ordering::Relaxed);
        for _ in 0..3 {
            g.rt.frame(&mut g.s, &NetInput::default(), STEP, now);
        }
        self.left += 1;
    }

    /// What a person at a seat does: new keys now and then.
    fn reroll(&mut self, i: usize) {
        let rng = &mut self.rng;
        let feet = {
            let g = &self.run.guests[i];
            g.s.player_info(PlayerSlot(g.seat.unwrap_or(GUEST.0)))
                .map(|p| p.feet)
        };
        let mut walk = [0i8; 3];
        for w in &mut walk {
            *w = match rng.below(4) {
                0 => 0,
                1 => 127,
                2 => -127,
                _ => rng.below(255) as i8,
            };
        }
        let mut hold = 0u16;
        for bit in [
            held::JUMP,
            held::CROUCH,
            held::SPRINT,
            held::ALT_FIRE,
            held::THIRD_PERSON,
            held::ZOOMED,
            held::AUTO_AIM,
        ] {
            if rng.one_in(4) {
                hold |= bit;
            }
        }
        let aim = match (rng.below(3), feet) {
            (0, Some(feet)) => Aim::At(
                feet + Vec3::new(
                    rng.below(41) as f32 - 20.0,
                    rng.below(21) as f32 - 10.0,
                    rng.below(41) as f32 - 20.0,
                ),
            ),
            _ => Aim::Nothing,
        };
        self.run.guests[i].play = Some(Play {
            aim,
            fire: rng.one_in(2),
            weapon: rng.one_in(2).then(|| rng.below(17) as u16),
            press: 0,
            hold,
            walk,
        });
    }
}

impl Beside for Rig {
    fn before(&mut self, d: &mut Driver, delta: Duration) {
        self.frames += 1;
        let us = delta.as_micros() as u64;
        self.with(d, |run| {
            // The statistics are up on the host: nothing comes after them.
            if run.d.a.level_end.is_none() {
                run.clock.fetch_add(us, Ordering::Relaxed);
            }
        });
        for i in 0..self.run.guests.len() {
            if self.rng.one_in(20) {
                self.reroll(i);
            }
            // A key goes down for one frame.
            let bits = [
                pressed::USE,
                pressed::RELOAD,
                pressed::GRENADE,
                pressed::BOMB,
                pressed::RESPAWN,
                pressed::SKIP_CAMERA,
                pressed::PING,
            ];
            let press = if self.rng.one_in(8) {
                bits[self.rng.below(bits.len() as u64) as usize]
            } else {
                0
            };
            let g = &mut self.run.guests[i];
            g.dt = delta.as_secs_f32();
            if let Some(play) = g.play.as_mut() {
                play.press = press;
            }
        }
    }

    fn after(&mut self, d: &mut Driver, _delta: Duration) {
        self.with(d, |run| {
            // A host that has left to the main menu has no game: its guests are gone with it.
            if run.d.a.coop.is_none() {
                let gone: Vec<Guest> = std::mem::take(&mut run.guests);
                for mut g in gone {
                    g.rt.disconnect();
                }
                return;
            }
            let now = run.clock.load(Ordering::Relaxed);
            run.d.frames += 1;
            run.after_frame(now, true);
        });
    }

    fn chance(&mut self, d: &mut Driver, rng: &mut Stream) {
        // A guest comes.
        if rng.one_in(300) && self.run.guests.len() < MOST && d.a.coop.is_some() {
            let name = PACK[(self.joined as usize) % PACK.len()];
            self.joined += 1;
            self.with(d, |run| run.join(name));
            self.most = self.most.max(self.run.guests.len());
        }
        // A guest goes.
        if rng.one_in(500) && !self.run.guests.is_empty() {
            let i = rng.below(self.run.guests.len() as u64) as usize;
            let g = self.run.guests.remove(i);
            self.say_goodbye(g);
        }
        // A guest dies, and for half of them the host changes the level before he is up again.
        if rng.one_in(700) && d.a.coop.is_some() {
            let seats: Vec<u8> = self.run.guests.iter().filter_map(|g| g.seat).collect();
            if !seats.is_empty() {
                let seat = seats[rng.below(seats.len() as u64) as usize];
                self.killed += 1;
                self.with(d, |run| {
                    run.d.playing_mut().session.as_seat(PlayerSlot(seat), |s| {
                        s.hurt_by_world(1.0e6);
                    });
                });
                if rng.one_in(2) {
                    self.change_at = Some(self.frames + 60 + rng.below(120));
                }
            }
        }
        if self.change_at.is_some_and(|at| self.frames >= at) {
            self.change_at = None;
            let other = self.all[rng.below(self.all.len() as u64) as usize].clone();
            self.changes += 1;
            d.a.start_loading(&other);
        }
    }

    fn level(&mut self, d: &mut Driver) {
        self.levels += 1;
        self.change_at = None;
        let gone: Vec<Guest> = std::mem::take(&mut self.run.guests);
        for g in gone {
            self.say_goodbye(g);
        }
        let Some(id) = d.playing().map(|p| p.level_id.clone()) else {
            return;
        };
        if d.a.coop.is_none() {
            return;
        }
        self.with(d, |run| {
            run.level = id;
            run.join("Ann");
        });
        self.joined += 1;
        self.most = self.most.max(self.run.guests.len());
    }

    fn lines(&mut self) -> Vec<String> {
        vec![format!(
            "RECKLESS co-op: {} guests joined, {} left, {} killed, {} level changes with a guest dead, {} levels, at most {} at once, {} at the end",
            self.joined,
            self.left,
            self.killed,
            self.changes,
            self.levels,
            self.most,
            self.run.guests.len()
        )]
    }
}

/// The reckless player `r`, who is to play a hosted game with reckless guests.
pub(in crate::app::campaign_tests) fn attach(
    r: &mut Reckless<'_>,
    level: &str,
    seed: u64,
    all: &[String],
) -> bool {
    let asks = Arc::new(Asks {
        link: LinkConfig::default(),
        bursts: false,
        guest_does: false,
        most: 0.0,
        late: 0.0,
        dies: 0.0,
        all: false,
        lives: 6.0,
        pack: 1,
        dies_all: false,
        bad_last: false,
    });
    let Some(mut run) = Run::start(level, None, asks) else {
        return false;
    };
    run.mend_guest = false;
    // The run's driver is the one with the hosted game: the reckless player takes it, the run keeps the spare one.
    std::mem::swap(&mut run.d, &mut r.d);
    r.prepare();
    r.beside = Some(Box::new(Rig {
        run,
        all: all.to_vec(),
        rng: Stream::new("co-op", seed),
        frames: 0,
        change_at: None,
        joined: 0,
        left: 0,
        killed: 0,
        changes: 0,
        levels: 0,
        most: 0,
    }));
    r.arm();
    true
}
