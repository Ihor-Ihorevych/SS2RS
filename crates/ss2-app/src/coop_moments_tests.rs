//! T08-114: joining, leaving and coming back at a bad moment. The rig of the tests beside it ([`super`]), the
//! moments nobody chooses: a player goes while something is held for him, comes while something is over, is away for
//! longer than his patience, or the host's machine stands still.

use super::*;

/// Ann (seat 1) and Bo (seat 2) in the host's first level.
fn two_guests() -> Rig {
    let mut r = Rig::new();
    r.add_peer("Ann", link(20, 0, false, false), 601, acting());
    r.add_peer("Bo", link(30, 0, false, false), 602, acting());
    r.change_level("1_1_first");
    r.seconds(3.0);
    assert_eq!((r.peers[0].seat(), r.peers[1].seat()), (Some(1), Some(2)));
    r
}

/// How far behind the host guest `i` draws the others, in milliseconds.
fn drawn_late_ms(r: &Rig, i: usize) -> u64 {
    r.peers[i].rt.link().endpoint().interpolation_delay_us() / 1000
}

// ---- the host's machine stands still ------------------------------------------------------------------------------

/// The host's statistics, his loading and his long frames are no weather on the line: the others are drawn as little
/// late afterwards as before.
#[test]
fn a_host_who_stood_still_does_not_make_the_others_late() {
    for secs in [0.4, 1.0, 3.0] {
        for frozen in [false, true] {
            let mut r = two_guests();
            r.seconds(4.0);
            let before = drawn_late_ms(&r, 0);
            if frozen {
                // His whole machine: nothing is answered.
                for _ in 0..(secs * 60.0) as u64 {
                    r.now += FRAME_US;
                    r.step_peers();
                }
            } else {
                r.host_busy(secs);
            }
            let mut worst = 0;
            r.run_with(180, |r, _| worst = worst.max(drawn_late_ms(r, 0)));
            println!("{secs} s, frozen {frozen}: {before} ms before, at most {worst} ms after");
            assert!(
                worst <= before + 40,
                "{secs} s, frozen {frozen}: {before} -> {worst}"
            );
        }
    }
}

// ---- a player comes back ------------------------------------------------------------------------------------------

/// Ann's game crashed and she started it again: the seat that is held for her is hers, though the new program has
/// another token, and her old body does not stand about for a minute. She is not told that her own name is taken when she
/// is back before the host has given up the old connection (T08-115).
#[test]
fn a_guest_who_started_his_game_again_gets_the_seat_that_is_held_for_him() {
    for secs in [5.0, 20.0] {
        let mut r = two_guests();
        r.peers[0].running = false;
        r.seconds(secs);
        assert_eq!(r.hs.player_name(PlayerSlot(1)), Some("Ann"), "held");
        r.add_peer("ann", link(20, 0, false, false), 603, acting());
        r.seconds(4.0);
        assert_eq!(
            r.peers[2].seat(),
            Some(1),
            "{secs} s: {:?}",
            r.peers[2].rt.state()
        );
        assert_eq!(r.hs.player_name(PlayerSlot(1)), Some("ann"));
        assert_eq!(r.hs.player_name(PlayerSlot(3)), None, "one Ann is enough");
        settle(&mut r, 8.0);
    }
}

/// Somebody who plays keeps his name.
#[test]
fn a_guest_with_the_name_of_one_who_plays_is_not_let_in() {
    let mut r = two_guests();
    r.seconds(6.0);
    r.add_peer("ann", link(20, 0, false, false), 603, acting());
    r.seconds(4.0);
    assert_eq!(r.peers[2].seat(), None, "{:?}", r.peers[2].rt.state());
    assert_eq!(r.peers[0].seat(), Some(1));
}

/// In a full game he is not turned away because of himself.
#[test]
fn a_guest_who_started_his_game_again_is_let_into_a_full_game() {
    let mut r = two_guests();
    r.add_peer("Cy", link(20, 0, false, false), 603, acting());
    r.seconds(3.0);
    assert_eq!(r.peers[2].seat(), Some(3));
    r.peers[1].running = false;
    r.seconds(15.0);
    r.add_peer("Di", link(20, 0, false, false), 604, acting());
    r.seconds(3.0);
    assert_eq!(r.peers[3].seat(), None, "Bo's seat is held");
    r.add_peer("Bo", link(20, 0, false, false), 605, acting());
    r.seconds(4.0);
    assert_eq!(r.peers[4].seat(), Some(2), "{:?}", r.peers[4].rt.state());
}

/// The host holds a seat for a minute; its player tries for as long.
#[test]
fn a_guest_tries_for_as_long_as_his_seat_is_held() {
    for secs in [40.0, 62.0] {
        let mut r = two_guests();
        r.cut_off(0, secs, |_| {});
        r.seconds(7.0);
        assert_eq!(
            r.peers[0].seat(),
            Some(1),
            "{secs} s: {:?}",
            r.peers[0].rt.state()
        );
        settle(&mut r, 6.0);
    }
    // And no longer: the host is gone.
    let mut r = two_guests();
    r.cut_off(0, 74.0, |_| {});
    assert!(
        matches!(r.peers[0].rt.state(), ConnState::Lost(_)),
        "{:?}",
        r.peers[0].rt.state()
    );
}

// ---- the host's program is started again --------------------------------------------------------------------------

impl Rig {
    /// The host's program crashes; after `secs` it runs again at the same address and plays `level` for `ahead` seconds
    /// before the guests are let in again.
    fn host_starts_again(&mut self, secs: f32, level: &str, ahead: f32) {
        for p in &self.peers {
            p.dark.set(true);
        }
        self.seconds(secs);
        self.host = host_over(self.net.node_again(self.server));
        self.host_since = self.now;
        self.change_level(level);
        self.seconds(ahead);
        for p in &self.peers {
            p.dark.set(false);
        }
    }
}

/// The guests' programs are the same all the while: they must not take the new host's numbers (of ticks, of events, of
/// level starts) for those of the one before, whether they are lower than those or already higher.
#[test]
fn a_host_who_was_started_again_is_followed_by_the_guests_of_before() {
    for (secs, ahead) in [(14.0, 0.2), (12.0, 20.0)] {
        let mut r = two_guests();
        // Something that is told as an event, so that the guests have a number to take for the new host's.
        some_fight(&mut r);
        let ticks = r.host.tick();
        r.host_starts_again(secs, "1_2_second", ahead);
        println!("{ticks} ticks before, {} now", r.host.tick());
        assert_eq!(r.host.tick() > ticks, ahead > 1.0);
        r.seconds(10.0);
        for p in &r.peers {
            assert!(p.seat().is_some(), "{}: {:?}", p.name, p.rt.state());
            let level = p.rt.announced().map(|a| a.level.as_str());
            assert_eq!(level, Some("1_2_second"), "{} knows the level", p.name);
            assert_eq!(p.loaded, 1, "{} loaded it", p.name);
        }
        some_fight(&mut r);
        assert_same_fight(&r);
        settle(&mut r, 8.0);
    }
}

// ---- a player joins at a bad moment -------------------------------------------------------------------------------

/// The chapter is over and the host reads its statistics, or loads the next level: who joins then waits and begins the
/// next level with the others.
#[test]
fn who_joins_during_the_statistics_begins_the_next_level_with_the_others() {
    let mut r = two_guests();
    r.host_busy(2.0);
    r.add_peer("Cy", link(20, 0, false, false), 606, acting());
    r.host_busy(12.0);
    let state = r.peers[2].rt.state();
    assert!(
        !matches!(state, ConnState::Lost(_) | ConnState::Refused(_)),
        "{state:?}"
    );
    r.go_on("1_2_second");
    assert_eq!(r.hs.seat_count(), 4);
    some_fight(&mut r);
    assert_same_fight(&r);
}

/// Everybody is out of lives and somebody joins: he has a full set, so the team plays on.
#[test]
fn who_joins_a_team_that_is_out_of_lives_plays_on_for_it() {
    let mut r = two_guests();
    for slot in [PlayerSlot::HOST, PlayerSlot(1), PlayerSlot(2)] {
        r.hs.as_seat(slot, |s| s.game_mode_mut().set_lives_state(0, true));
    }
    r.seconds(0.5);
    assert!(r.hs.game_over());
    assert!(r.peers[0].s.game_over(), "Ann's screen says so");
    r.add_peer("Cy", link(20, 0, false, false), 607, acting());
    r.seconds(4.0);
    assert_eq!(r.peers[2].seat(), Some(3));
    assert!(!r.hs.game_over());
    for p in &r.peers {
        assert!(!p.s.game_over(), "{}'s game goes on", p.name);
    }
    // What he comes back with when all start the chapter again is each one's own.
    assert!(r.hs.player_info(PlayerSlot(3)).is_some_and(|p| p.alive));
}

// ---- a scene plays ------------------------------------------------------------------------------------------------

/// A camera of a script (id 400) with a clip of two seconds, in the level of everybody.
fn with_a_camera(r: &mut Rig) -> EntityId {
    let clip = ss2_format_ans::Animation {
        name: "Default".into(),
        first_frame: 0,
        last_frame: 60,
        seconds_per_frame: 1.0 / 30.0,
        fps: 30.0,
        translations: Vec::new(),
        rotations: Vec::new(),
        scalars: Vec::new(),
        events: Vec::new(),
    };
    let record = Record {
        placement: Some(Transform::from_translation([0.0, 5.0, -20.0])),
        ..Record::new(400, "SCameraEntity")
    }
    .member("CEntity", "1", RecordValue::Int(400));
    let games = r.peers.iter_mut().map(|p| &mut p.s);
    let mut cameras = games.chain([&mut r.hs]).map(|s| {
        let world = s.gameplay_mut();
        let made = world.spawn_records(std::slice::from_ref(&record)).entities;
        let camera = made[0].1.expect("a camera");
        world.set_camera_animations(camera, vec![clip.clone()]);
        camera
    });
    let camera = cameras.next().expect("a guest");
    assert!(cameras.all(|c| c == camera));
    camera
}

/// T09-869: the scene the host's script plays is the view of every guest, with his own body in it, and when it is over or
/// two of the three have voted to skip it (T08-171: one alone skips nothing) everybody looks out of his own eyes again, where the host has him. (That he stands still
/// meanwhile is the work of each machine's `CutsceneLock`.)
#[test]
fn a_scene_is_everybodys_and_gives_everybody_his_own_view_back() {
    for voters in 0..=2 {
        let skipped = voters == 2;
        let mut r = two_guests();
        let camera = with_a_camera(&mut r);
        for voter in &mut r.peers[..voters] {
            voter.script = Box::new(|f| NetInput {
                pressed: if f % 60 == 0 {
                    ss2_game::coop::pressed::SKIP_CAMERA
                } else {
                    0
                },
                ..NetInput::default()
            });
        }
        r.seconds(0.5);
        assert!(r.peers.iter().all(|p| !p.s.shows_own_body()));
        assert!(r.hs.gameplay_mut().play_camera(camera, "Default"));
        r.run(15);
        for p in &r.peers {
            let shown = p.s.gameplay().current_camera().expect("shown");
            assert_eq!(shown.entity, camera, "{}", p.name);
            assert!(p.s.shows_own_body(), "{}", p.name);
        }
        let mut frames = 15;
        while r.hs.gameplay().current_camera().is_some() {
            r.run(1);
            frames += 1;
            assert!(frames < 200, "it ends");
        }
        assert_eq!(frames < 90, skipped, "{voters} votes, {frames} frames");
        r.seconds(0.5);
        for p in &r.peers {
            assert!(p.s.gameplay().current_camera().is_none(), "{}", p.name);
            assert!(!p.s.shows_own_body(), "{}", p.name);
            let on_the_host = ss2_core::math::Vec3::from_array(r.feet(p.seat().expect("seated")));
            let apart = on_the_host.distance(p.s.feet());
            assert!(apart < 0.05, "{} is {apart} m from where he was", p.name);
        }
    }
}
