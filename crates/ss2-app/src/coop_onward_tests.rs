//! T08-113: a co-op game that goes on. The other tests seat the players once and play one level; here a host and two
//! guests ([`two_guests`]) play on: a second level ([`Rig::go_on`]), a host who stands still for a while
//! ([`Rig::host_busy`]), a guest who is cut off ([`Rig::cut_off`]) while something happens that is told only once.

use super::*;
use ss2_game::play::coop_replication::NetEvent;

/// Ann (seat 1) and Bo (seat 2) in the host's first level, on good links, in step with him.
fn two_guests() -> Rig {
    let mut r = Rig::new();
    r.add_peer("Ann", link(20, 0, false, false), 501, acting());
    r.add_peer("Bo", link(30, 0, false, false), 502, acting());
    r.change_level("1_1_first");
    r.seconds(3.0);
    r.assert_seated();
    r
}

impl Rig {
    /// Both guests sit where they sat and follow the level start the host plays.
    #[track_caller]
    pub(super) fn assert_seated(&self) {
        let level = self.host.level().expect("a level").counter;
        for (i, p) in self.peers.iter().enumerate().filter(|(_, p)| p.running) {
            assert_eq!(
                p.seat(),
                Some(i as u8 + 1),
                "{}: {:?}",
                p.name,
                p.rt.state()
            );
            assert_eq!(p.rt.session_counter(), level, "{} is elsewhere", p.name);
        }
    }

    /// The host goes on to level `name`, the guests load it and are in step with him.
    #[track_caller]
    pub(super) fn go_on(&mut self, name: &str) {
        self.change_level(name);
        self.seconds(3.0);
        self.assert_seated();
    }

    /// The host's world stands still for `secs` (his statistics, a level that loads) while the guests play on.
    pub(super) fn host_busy(&mut self, secs: f32) {
        for _ in 0..(secs * 60.0) as u64 {
            self.now += FRAME_US;
            self.frame += 1;
            self.host.idle(self.now - self.host_since);
            self.step_peers();
        }
    }

    /// The link of guest `i` is down for `secs`; `then` is what the host does a second after it broke.
    pub(super) fn cut_off(&mut self, i: usize, secs: f32, then: impl FnOnce(&mut Rig)) {
        self.peers[i].dark.set(true);
        self.seconds(1.0);
        then(self);
        self.seconds(secs - 1.0);
        self.peers[i].dark.set(false);
    }

    /// Guest `i` holds the forward key from now on.
    pub(super) fn walk(&mut self, i: usize) {
        self.peers[i].script = walking(0, 100, u64::MAX);
    }

    /// How far the host moves the player in `slot` in `secs`.
    pub(super) fn moves(&mut self, slot: u8, secs: f32) -> f32 {
        let from = self.feet(slot);
        self.seconds(secs);
        let to = self.feet(slot);
        (to[0] - from[0]).hypot(to[2] - from[2])
    }
}

#[test]
fn a_second_level_is_played_as_the_first() {
    let mut r = two_guests();
    r.go_on("1_2_second");
    some_fight(&mut r);
    assert_same_fight(&r);
    r.go_on("1_3_third");
    settle(&mut r, 8.0);
}

/// The announcement of a level is told once and forgotten after ten seconds, and the seat of a guest whose link broke
/// is kept for a minute: he came back to a level nobody plays any more and stayed in it.
#[test]
fn a_guest_cut_off_while_the_host_went_on_is_told_the_level_when_he_is_back() {
    for secs in [13.0, 25.0] {
        let mut r = two_guests();
        r.cut_off(0, secs, |r| r.change_level("1_2_second"));
        r.seconds(8.0);
        r.assert_seated();
        settle(&mut r, 8.0);
    }
}

/// The same, over two levels.
#[test]
fn a_guest_cut_off_for_two_levels_follows_to_the_last() {
    let mut r = two_guests();
    r.cut_off(1, 24.0, |r| {
        r.change_level("1_2_second");
        r.seconds(5.0);
        r.change_level("1_3_third");
    });
    r.seconds(8.0);
    r.assert_seated();
    settle(&mut r, 8.0);
}

/// The guests' clocks run on while the host's world stands: their keys were not sent until it had caught up.
#[test]
fn a_guest_can_move_at_once_when_the_hosts_world_goes_on() {
    for secs in [1.0, 4.0, 9.0] {
        let mut r = two_guests();
        r.walk(0);
        r.host_busy(secs);
        r.seconds(0.7);
        let moved = r.moves(1, 0.5);
        assert!(moved > 1.5, "{secs} s: {moved} m in half a second");
    }
}

/// The same when the host was loading the next level meanwhile.
#[test]
fn a_guest_can_move_at_once_on_a_level_that_took_the_host_long_to_load() {
    let mut r = two_guests();
    r.host_busy(8.0);
    r.change_level("1_2_second");
    r.seconds(1.5);
    r.assert_seated();
    r.walk(0);
    r.seconds(0.3);
    let moved = r.moves(1, 0.5);
    assert!(moved > 1.5, "{moved} m in half a second");
}

/// The keys a guest held as the level ended are of that level.
#[test]
fn the_keys_held_as_a_level_ends_move_nobody_on_the_next() {
    let mut r = two_guests();
    r.walk(0);
    r.seconds(1.0);
    // The host reads his statistics: the last inputs wait on his machine.
    r.host_busy(2.0);
    r.peers[0].load_frames = 5 * 60;
    r.change_level("1_2_second");
    let moved = r.moves(1, 2.0);
    assert!(moved < 0.05, "he is loading and went {moved} m");
}

/// The end of the campaign is told once, and the host's world stands from then on: no snapshot follows it.
#[test]
fn a_guest_who_comes_back_at_the_campaigns_end_is_told_of_it() {
    let mut r = two_guests();
    r.go_on("5_4_last");
    r.peers[0].dark.set(true);
    r.seconds(12.0);
    let end = NetEvent::CampaignEnd("Movies/END.ogv".into());
    crate::coop_runtime::HostLink::send_event(r.host.link_mut(), &end.encode());
    r.peers[0].dark.set(false);
    r.peers[0].s.take_replica_events();
    r.host_busy(6.0);
    let told = r.peers[0].s.take_replica_events();
    assert!(told.contains(&end), "{told:?}");
}

/// Ann's machine stood for longer than her seat is kept, and it was given to Cy: she comes back to another seat.
#[test]
fn a_guest_whose_seat_was_given_away_gets_another() {
    let mut r = two_guests();
    r.go_on("1_2_second");
    r.peers[0].running = false;
    r.seconds(75.0);
    r.add_peer("Cy", link(20, 0, false, false), 503, acting());
    r.seconds(5.0);
    assert_eq!(r.peers[2].seat(), Some(1));
    r.peers[0].running = true;
    r.seconds(10.0);
    assert_eq!(r.peers[0].seat(), Some(3), "{:?}", r.peers[0].rt.state());
    assert_eq!(r.peers[0].s.local_player(), PlayerSlot(3));
    assert_eq!(r.hs.player_name(PlayerSlot(1)), Some("Cy"));
    for p in &r.peers {
        assert_eq!(p.s.team(), r.hs.team(), "{}", p.name);
    }
    settle(&mut r, 8.0);
}
