//! T09-027d, data-gated: `1_4_approachingcity` from its start into the next level, on foot and in
//! its rides, with no teleport. The player cannot die and is given the minigun.

use ss2_vfs::Vfs;
use ss2_world::nav::NavGraph;

use super::*;

/// The level's navigation mesh: what a person sees as the way round the rocks.
pub(super) fn navigation(level: &str) -> NavGraph {
    let dir = ss2_testkit::game_data_dir().expect("game data");
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let levels = ss2_vfs::levels::discover_levels(&vfs).expect("levels");
    let info = levels
        .iter()
        .find(|l| l.id.eq_ignore_ascii_case(level))
        .expect("the level");
    NavGraph::from_wld_bytes(&vfs.read(&info.wld).expect("the world"))
        .expect("a readable world")
        .expect("a navigation mesh")
}

pub(super) fn flat(a: Vec3, b: Vec3) -> f32 {
    Vec3::new(a.x - b.x, 0.0, a.z - b.z).length()
}

pub(super) struct City {
    pub(super) d: Driver,
    pub(super) nav: NavGraph,
    /// Which way to step aside the next time the way is blocked.
    pub(super) side: bool,
}

impl City {
    /// Press and let go of `key`.
    pub(super) fn press(&mut self, key: KeyCode) {
        self.d.key(key, true);
        self.d.frame();
        if self.d.playing().is_some() {
            self.d.key(key, false);
            self.d.frame();
        }
    }

    /// Back off what the player is caught on, to one side and then the other.
    pub(super) fn back_off(&mut self) {
        let side = if self.side { KeyCode::A } else { KeyCode::D };
        self.side = !self.side;
        for key in [KeyCode::S, side, KeyCode::Space] {
            self.d.key(key, true);
        }
        self.d.wait(1.0);
        if self.d.playing().is_none() {
            return;
        }
        for key in [KeyCode::S, side, KeyCode::Space] {
            self.d.key(key, false);
        }
    }

    /// Walk (or drive) towards `to` the way the navigation mesh goes, for at most `seconds`;
    /// whether the player came within `reach` of it in the level plane.
    pub(super) fn travel(&mut self, to: Vec3, reach: f32, seconds: f32) -> bool {
        let end = self.d.time() + seconds;
        while self.d.on_level() {
            let feet = self.d.session().feet();
            if flat(feet, to) <= reach {
                return true;
            }
            if self.d.time() >= end {
                return false;
            }
            let path = self
                .nav
                .find_path(feet, to)
                .unwrap_or_else(|| vec![feet, to]);
            let next = path
                .iter()
                .skip(1)
                .copied()
                .find(|p| flat(feet, *p) > 1.5)
                .unwrap_or(to);
            let leg = (flat(feet, next) / 6.0 + 0.7)
                .min(end - self.d.time())
                .min(2.5);
            let near = if flat(next, to) < 0.1 { reach } else { 1.2 };
            if !self.d.walk_to(next, near, leg)
                && self.d.playing().is_some()
                && flat(feet, self.d.session().feet()) < 1.0
            {
                self.back_off();
            }
        }
        true
    }

    /// Shoot at `id` for as long as it hurts; `true` once it is dead.
    pub(super) fn shoot(&mut self, id: EntityId) -> bool {
        let mut health = f32::MAX;
        let mut check = self.d.time() + 1.5;
        loop {
            // At the middle of the body: a big spider's is far over its feet.
            let Some((at, now, airborne)) = self
                .d
                .session()
                .gameplay()
                .puppet(id)
                .filter(|p| p.alive && p.present())
                .map(|p| {
                    (
                        p.position + Vec3::Y * (p.hull.top * 0.6).max(1.0),
                        p.health,
                        matches!(p.ground.footing(), ss2_game::ground::Footing::Unknown),
                    )
                })
            else {
                self.d.set_firing(false);
                return true;
            };
            if health == f32::MAX {
                health = now;
                if airborne {
                    check = self.d.time() + 5.0;
                }
            }
            if self.d.time() >= check {
                if now >= health {
                    self.d.set_firing(false);
                    return false;
                }
                health = now;
                // A flier that dodges takes longer to hit (T09-674: the jet packers of `1_6`).
                check = self.d.time() + if airborne { 5.0 } else { 1.5 };
            }
            self.d.playing_mut().session.look_at(at);
            self.d.set_firing(true);
            if !self.d.frame() {
                return true;
            }
        }
    }

    /// The enemies within `range` of the player, nearest first.
    pub(super) fn near_enemies(&self, range: f32) -> Vec<(EntityId, Vec3)> {
        let feet = self.d.session().feet();
        let mut enemies = self.d.enemies();
        enemies.retain(|e| e.1.distance(feet) < range);
        enemies.sort_by(|a, b| a.1.distance(feet).total_cmp(&b.1.distance(feet)));
        enemies
    }

    /// Fight and walk until `done`: whatever is near is shot (walking up to it when the shots do
    /// not land), and with nothing near the player makes for the next of `goals`.
    #[track_caller]
    fn advance(
        &mut self,
        what: &str,
        goals: &[Vec3],
        seconds: f32,
        done: impl Fn(&Driver) -> bool,
    ) {
        let started = self.d.time();
        let mut goal = 0;
        let mut missed = 0;
        while !done(&self.d) {
            if self.d.playing().is_none() {
                return;
            }
            assert!(
                self.d.time() - started < seconds,
                "{what} did not happen in {seconds} s; feet {}; enemies {:?}; last events {:#?}\n{}",
                self.d.session().feet(),
                self.near_enemies(200.0),
                self.d.recent(40),
                self.d.unsupported()
            );
            if self.d.session().riding().is_none() {
                self.d.arm();
            }
            let enemies = self.near_enemies(130.0);
            // After a few that cannot be hit from here, on towards the goal: a way on may be
            // what brings them into the open.
            if missed < enemies.len().min(3) {
                if self.shoot(enemies[missed].0) {
                    missed = 0;
                } else {
                    missed += 1;
                }
                continue;
            }
            missed = 0;
            let to = goals[goal % goals.len()];
            if self.travel(to, 1.5, 4.0) {
                goal += 1;
                self.d.wait(0.5);
            }
        }
    }

    /// The vehicle nearest to `at` (turrets are not vehicles).
    #[track_caller]
    pub(super) fn vehicle_near(&self, at: Vec3) -> EntityId {
        let world = self.d.session().gameplay();
        world
            .rides()
            .filter(|&id| {
                world
                    .ride_profile(id)
                    .is_some_and(|p| matches!(p.kind, RideKind::Ground(_)))
            })
            .filter_map(|id| Some((id, world.puppet(id)?.position)))
            .min_by(|a, b| a.1.distance(at).total_cmp(&b.1.distance(at)))
            .expect("a vehicle")
            .0
    }

    /// Walk up to `ride` and get in with the use key.
    #[track_caller]
    pub(super) fn board(&mut self, ride: EntityId) {
        for attempt in 0..12 {
            let world = self.d.session().gameplay();
            let profile = world.ride_profile(ride).expect("a ride");
            let seat = world.ride_point(ride, profile.seats[0].at).expect("a seat");
            let beside = world.exit_point(ride, 0).expect("a way in");
            let out = Vec3::new(beside.x - seat.x, 0.0, beside.z - seat.z).normalize_or(Vec3::X);
            let turn = ss2_core::math::Quat::from_rotation_y(attempt as f32 * 1.1);
            let stand = seat + turn * out * (flat(beside, seat) + 0.5);
            self.travel(stand, 0.8, 10.0);
            self.d.playing_mut().session.look_at(seat);
            let key = self.d.use_key();
            self.press(key);
            if self.d.session().riding() == Some(ride) {
                return;
            }
        }
        panic!(
            "the use key did not get into the ride; feet {}, ride {:?}",
            self.d.session().feet(),
            self.d.session().gameplay().puppet(ride).map(|p| p.position)
        );
    }
}

#[test]
fn the_city_approach_is_walked_and_driven_into_the_next_level() {
    let _ = ss2_testkit::require_game_data!();
    let d = Driver::start("1_4_approachingcity").expect("game data");
    let mut c = City {
        d,
        nav: navigation("1_4_approachingcity"),
        side: false,
    };
    c.d.wait(3.0);
    assert!(c.d.seen("Started@Chapter001"));
    let at = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
    let pad = at(-186.0, 50.0, 527.0);

    // Chapter 1: the dropships' soldiers, then onto the landing pad.
    c.advance(
        "the landing pad is taken",
        &[at(-248.0, 53.0, 570.0), pad],
        400.0,
        |d| d.seen("Finished@Chapter001"),
    );
    // Chapter 2: hold the pad, then take the rocket launcher the Simbas drop.
    c.advance(
        "the rocket launcher is picked up",
        &[pad, at(-196.0, 48.0, 528.0)],
        600.0,
        |d| d.seen("Finished@Chapter002"),
    );
    // Chapters 3 and 4: through the canyon.
    c.advance(
        "the canyon is entered",
        &[at(-209.0, 55.0, 455.0), at(-193.0, 65.0, 407.0)],
        400.0,
        |d| d.seen("Finished@Chapter003"),
    );
    c.advance(
        "the canyon is passed",
        &[
            at(-181.0, 54.0, 373.0),
            at(-146.0, 62.0, 314.0),
            at(-120.0, 61.0, 283.0),
        ],
        500.0,
        |d| d.seen("Finished@Chapter004"),
    );

    // Chapter 5: roll in the ball.
    assert!(
        c.d.run_until(20.0, |d| d.seen("Started@Chapter005")),
        "chapter 5"
    );
    c.d.wait(5.0);
    let ball = c.vehicle_near(at(-129.0, 59.0, 238.0));
    c.board(ball);
    for goal in [
        at(-123.0, 62.0, 271.0),
        at(-156.0, 55.0, 221.0),
        at(-93.0, 55.0, 145.0),
        at(-68.0, 55.0, 71.0),
    ] {
        assert!(
            c.travel(goal, 4.0, 60.0),
            "the ball did not reach {goal}: {}",
            c.d.session().feet()
        );
        assert_eq!(c.d.session().riding(), Some(ball), "still rolling");
    }
    // The ball is shot to pieces on the way up, or gets there: either way to the end.
    c.advance(
        "the canyon's end is reached",
        &[at(10.0, 64.0, -5.0), at(32.0, 50.0, -14.0)],
        300.0,
        |d| d.seen("Finished@Chapter005"),
    );

    // Chapter 6: the ambush and the corridor.
    c.advance(
        "the corridor is passed",
        &[
            at(75.0, 47.0, -16.0),
            at(103.0, 58.0, -77.0),
            at(152.0, 60.0, -140.0),
        ],
        600.0,
        |d| d.seen("Finished@Chapter006"),
    );

    // Chapter 7: the Simba arrives in a hover fighter, gets out where its way ends and waves;
    // take it.
    let arrival = at(169.0, 47.0, -190.0);
    c.advance("the hover fighter is there", &[arrival], 200.0, |d| {
        d.events
            .iter()
            .skip_while(|(_, e)| e != "Started@Chapter007")
            .any(|(_, e)| e == "StoppedRiding@?")
    });
    c.d.wait(5.0);
    let hover = c.vehicle_near(arrival);
    c.board(hover);
    c.d.expect("Finished@Chapter007", 5.0);

    // Chapter 8: fight the tank cavalry.
    c.advance(
        "the cavalry is beaten",
        &[at(201.0, 46.0, -223.0), at(246.0, 51.0, -277.0)],
        900.0,
        |d| d.seen("Finished@Chapter008"),
    );
    // Chapter 9: the big spiders and the way out.
    c.advance(
        "the spiders are beaten",
        &[at(246.0, 51.0, -277.0)],
        900.0,
        |d| d.seen("DeactivateMe@Chapter008Objective"),
    );
    // No fall out of the world and no game over put the player anywhere it did not walk to.
    assert_eq!((c.d.session().respawns(), c.d.continues), (0, 0));
    c.advance(
        "the level is left",
        &[at(311.0, 61.0, -369.0)],
        400.0,
        |d| d.playing().is_none(),
    );

    c.d.until_loaded();
    let playing = c.d.playing().expect("playing");
    assert!(
        playing.session.gameplay().player_starts().iter().any(|s| s
            .next_level
            .as_deref()
            .is_some_and(|n| n.to_ascii_lowercase().contains("1_6_"))),
        "not 1_5 but {}",
        playing.name
    );
    let weapons = playing.weapons.as_ref().expect("an inventory");
    assert!(weapons.owned().contains(MINIGUN), "the minigun is carried");
}
