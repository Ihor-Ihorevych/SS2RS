//! T08-018b: the parts of a snapshot add up to its length, and reporting them changes no byte.

use super::tests::{pair, run};
use super::*;

#[test]
fn the_parts_add_up_to_the_snapshot() {
    let (host, _replica) = pair();
    let net = host.gameplay().replica_capture();
    let players = session_players(&host);
    let mut parts = parts::SnapshotParts::default();
    let bytes = write_snapshot(&host, PlayerSlot(1), &net, &players, None, &mut parts);
    assert_eq!(parts.total() as usize, bytes.len());
    // The 4 header bytes and the player records are the first part.
    assert!(parts.bytes(parts::Part::Players) > 4);
}

#[test]
fn the_same_bytes_whatever_the_report() {
    let (mut host, _replica) = pair();
    run(&mut host, 10);
    let net = host.gameplay().replica_capture();
    let players = session_players(&host);
    let mut a = parts::SnapshotParts::default();
    let mut b = parts::SnapshotParts::default();
    let one = write_snapshot(&host, PlayerSlot(1), &net, &players, None, &mut a);
    let two = write_snapshot(&host, PlayerSlot(1), &net, &players, None, &mut b);
    assert_eq!(one, two);
    assert_eq!(a, b);
    // The public whole snapshot is that too.
    assert_eq!(encode_snapshot(&host, PlayerSlot(1)), one);
}

#[test]
fn the_host_keeps_the_parts_of_what_it_sent() {
    let (host, _replica) = pair();
    assert!(host.coop_snapshot_parts(PlayerSlot(1)).is_none());
    let bytes = encode_snapshot_budgeted(&host, PlayerSlot(1));
    let avg = host.coop_snapshot_parts(PlayerSlot(1)).expect("parts");
    // The first snapshot is whole: the average is exactly its parts.
    assert_eq!(avg.total() as usize, bytes.len());
    assert!(host.coop_snapshot_parts(PlayerSlot(2)).is_none());
}
