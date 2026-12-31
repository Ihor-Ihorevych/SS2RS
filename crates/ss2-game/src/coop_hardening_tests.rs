//! T08-059: what a hostile host sends (snapshots, events) may never panic or make the client allocate wildly.
//! Seeded and quick.

use super::tests::{every_kind, pair, run};
use super::*;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

#[test]
fn mutated_and_truncated_snapshots_never_panic_the_replica() {
    let (mut host, mut replica) = pair();
    run(&mut host, 30);
    let good = encode_snapshot(&host, PlayerSlot(1));
    // Truncated at (nearly) every length.
    for n in (0..good.len()).step_by(1.max(good.len() / 150)) {
        apply_snapshot(&mut replica, 1000 + n as u32, 0, &good[..n]);
    }
    let mut rng = Rng(0xdead_beef_0bad_f00d);
    for i in 0..1500u32 {
        let mut b = good.clone();
        for _ in 0..=rng.below(6) {
            let at = rng.below(b.len());
            b[at] = match rng.below(4) {
                0 => 0xff,
                1 => 0x7f,
                2 => 0x00,
                _ => rng.next() as u8,
            };
        }
        if rng.below(5) == 0 {
            let cut = rng.below(b.len());
            b.truncate(cut);
        }
        apply_snapshot(&mut replica, 5000 + i, rng.next() as u32, &b);
    }
    // Pure noise, with the right version byte so the decoder goes on.
    for i in 0..500u32 {
        let n = rng.below(400);
        let mut b: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
        if let Some(v) = b.first_mut() {
            *v = VERSION;
        }
        apply_snapshot(&mut replica, 9000 + i, 0, &b);
    }
    // A good one still goes through afterwards.
    // The fuzzing may have mutated the epoch byte (right after the version) and moved the replica
    // to another epoch; a real host's next snapshot carries the epoch the replica now follows, so
    // give the good one the same.
    let applied = replica.replica_progress().1;
    let mut good = good;
    good[1] = replica.replica.as_ref().expect("replica").epoch;
    apply_snapshot(&mut replica, u32::MAX, 0, &good);
    assert!(replica.replica_progress().1 > applied);
}

#[test]
fn counts_larger_than_the_bytes_are_refused_without_a_big_allocation() {
    let (host, _) = pair();
    let good = encode_snapshot(&host, PlayerSlot(1));
    // Find where the puppet bitmap count sits by trying every u16 position set to 0xffff: whatever it hits,
    // the decoder must refuse or accept without reading past the bytes.
    for at in 0..good.len().saturating_sub(2) {
        let mut b = good.clone();
        b[at] = 0xff;
        b[at + 1] = 0xff;
        let _ = decode_snapshot(&b, &|(id, _)| id.to_u64() % 2 == 0);
        let mut b = good.clone();
        b[at..at + 4.min(good.len() - at)].fill(0xff);
        let _ = decode_snapshot(&b, &|(id, _)| id.to_u64() % 2 == 0);
    }
}

#[test]
fn a_hostile_score_and_players_do_not_overflow_or_seat_anyone_out_of_range() {
    let (host, mut replica) = pair();
    let good = encode_snapshot(&host, PlayerSlot(1));
    // The score field follows the players; make every i64 window an extreme and apply.
    let mut tick = 100;
    for at in 0..good.len().saturating_sub(8) {
        for v in [i64::MIN, i64::MAX] {
            let mut b = good.clone();
            b[at..at + 8].copy_from_slice(&v.to_le_bytes());
            tick += 1;
            apply_snapshot(&mut replica, tick, 0, &b);
        }
    }
}

#[test]
fn events_never_panic_in_decode_or_apply() {
    let (_, mut replica) = pair();
    let mut rng = Rng(0x1357_9bdf_2468_ace0);
    let valid: Vec<Vec<u8>> = every_kind().iter().map(NetEvent::encode).collect();
    for v in &valid {
        for n in 0..v.len() {
            let _ = NetEvent::decode(&v[..n]);
        }
    }
    // Every tag with noise behind it.
    for tag in 0..=255u8 {
        for _ in 0..20 {
            let n = rng.below(80);
            let mut b: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
            b.insert(0, tag);
            let _ = NetEvent::decode(&b);
        }
    }
    for _ in 0..2000 {
        let mut b = valid[rng.below(valid.len())].clone();
        for _ in 0..=rng.below(3) {
            let at = rng.below(b.len());
            b[at] = rng.next() as u8;
        }
        let _ = NetEvent::decode(&b);
        apply_event(&mut replica, &b);
    }
    // Before the first snapshot an event is only counted.
    let (_, mut fresh) = pair();
    for v in &valid {
        apply_event(&mut fresh, v);
    }
    // A flood is capped.
    let (host, mut r2) = pair();
    let snap = encode_snapshot(&host, PlayerSlot(1));
    apply_snapshot(&mut r2, 1, 0, &snap);
    for _ in 0..5000 {
        for v in &valid {
            apply_event(&mut r2, v);
        }
    }
    assert!(r2.replica_events_before_join() < 5000 * valid.len() as u32);
    let queued = r2.take_replica_events().len();
    assert!(queued <= MAX_REPLICA_EVENTS, "{queued}");
}

#[test]
fn a_hostile_view_tick_cannot_panic_or_rewind_past_the_limit() {
    let (mut host, _) = pair();
    run(&mut host, 40);
    for view_tick in [0, 1, 2, u32::MAX, u32::MAX - 1, 1 << 31, 25, 39, 40] {
        let ran = host.with_rewound_world(view_tick, |_| true);
        assert!(ran);
    }
    // Never further back than the limit: a tick 100 back is taken as the oldest allowed one.
    let now = host.net_tick();
    let far = now.saturating_sub(100);
    let a = host.rewound_puppet_positions(far).map(|v| v.len());
    let b = host
        .rewound_puppet_positions(now.saturating_sub(crate::play::coop_predict::MAX_REWIND_TICKS))
        .map(|v| v.len());
    assert_eq!(a, b);
}

/// T08-082: NaN inside a MessagePack blob (doors, corpses, clips, missiles) is refused; whole values pass.
#[test]
fn messagepack_with_a_nan_or_cut_short_is_refused() {
    let good =
        rmp_serde::to_vec(&(1.5_f32, f64::INFINITY, "text", vec![3_u8; 40], Some(-7_i64))).unwrap();
    assert!(free_of_nan(&good));
    assert!(!free_of_nan(&rmp_serde::to_vec(&(1_u8, f32::NAN)).unwrap()));
    assert!(!free_of_nan(
        &rmp_serde::to_vec(&vec![(2.0_f64, f64::NAN)]).unwrap()
    ));
    for n in 0..good.len() {
        assert!(!free_of_nan(&good[..n]), "{n}");
    }
    // A count no bytes follow, and deep nesting: no allocation, no recursion.
    assert!(!free_of_nan(&[0xdd, 0xff, 0xff, 0xff, 0xff]));
    assert!(!free_of_nan(&vec![0x91; 1_000_000]));
    let mut rng = Rng(0x2468_1357_9bdf_eca1);
    for _ in 0..5000 {
        let n = rng.below(64);
        let noise: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
        let _ = free_of_nan(&noise);
    }
}

#[test]
fn a_replica_takes_no_number_that_is_not_one_from_an_input() {
    for yaw in [f32::NAN, f32::INFINITY, 1.0e30] {
        let input = NetInput {
            yaw,
            ..NetInput::default()
        };
        assert!(!input.is_sane(), "{yaw}");
    }
}

/// T08-161: what is read of a game file is kept, so a host that makes up names gets only so many of them through.
#[test]
fn a_host_that_makes_up_file_names_is_not_listened_to_for_ever() {
    let (host, mut replica) = pair();
    apply_snapshot(&mut replica, 1, 0, &encode_snapshot(&host, PlayerSlot(1)));
    replica.fx.take();
    let mut heard = |name: String| {
        let event = NetEvent::Impact {
            surface: NetSurface::Model(name),
            point: Vec3::ZERO,
            normal: Vec3::Y,
            direction: Vec3::NEG_Y,
            seat: Some(PlayerSlot(0)),
        };
        apply_event(&mut replica, &event.encode());
        replica.fx.take().len()
    };
    let through: usize = (0..10_000).map(|i| heard(format!("Models/{i}.mdl"))).sum();
    assert_eq!(through, MAX_NAMED_FILES);
    assert_eq!(heard("Models/7.mdl".into()), 1, "those it knows go on");
}

/// T08-161: an event that names a file says so (a new kind of event has to be looked at here).
#[test]
fn the_files_of_an_event_are_known() {
    for event in every_kind() {
        let text = format!("{event:?}");
        let files = [".wav", ".mdl", ".ep", ".ogg"]
            .iter()
            .map(|kind| text.matches(&format!("{kind}\"")).count())
            .sum::<usize>();
        let known = event.file_names();
        // A puppet's sound names its scheme besides, which is kept too.
        let scheme = usize::from(matches!(event, NetEvent::PuppetSound { .. }));
        assert_eq!(known.len(), files + scheme, "{text}: {known:?}");
    }
}

/// T08-161: the next level's name is shown and logged: a snapshot with a megabyte of it is refused.
#[test]
fn a_snapshot_with_an_endless_name_is_refused() {
    let (mut host, mut replica) = pair();
    host.gameplay
        .replica_level_exit("Content/SeriousSam2/Levels/a/b.wld");
    apply_snapshot(&mut replica, 1, 0, &encode_snapshot(&host, PlayerSlot(1)));
    let applied = replica.replica_progress().1;
    assert_eq!(applied, 1);
    host.gameplay.replica_level_exit(&"x".repeat(100_000));
    apply_snapshot(&mut replica, 2, 0, &encode_snapshot(&host, PlayerSlot(1)));
    assert_eq!(replica.replica_progress().1, applied);
}
