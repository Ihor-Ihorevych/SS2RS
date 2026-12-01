//! Tests of the path-marker set (roadmap T09-046).

use ss2_core::math::{Quat, Vec3};
use ss2_sim::EntityId;

use super::*;

pub(crate) fn e(i: u32) -> EntityId {
    EntityId::new(i, 0)
}

/// A chain of markers `ids[0] -> ids[1] -> ...` (back links reversed), the i-th at `(10 i, 0, 0)`.
pub(crate) fn chain(ids: &[u32]) -> Markers {
    let mut markers = Markers::new();
    for (k, &id) in ids.iter().enumerate() {
        markers.insert(
            e(id),
            PathMarker {
                position: Vec3::new(10.0 * k as f32, 0.0, 0.0),
                rotation: Quat::IDENTITY,
                next: ids.get(k + 1).map(|&n| e(n)),
                back: k.checked_sub(1).map(|p| e(ids[p])),
                number: 1000 + id,
            },
        );
    }
    markers
}

#[test]
fn the_single_path_is_the_marker_its_next_chain_then_its_back_chain() {
    let markers = chain(&[1, 2, 3, 4, 5]);
    assert_eq!(
        markers.single_path(e(3)),
        [e(3), e(4), e(5), e(2), e(1)],
        "entry 0 is the marker, the next markers follow, the back chain after them"
    );
    assert_eq!(markers.single_path(e(1)), [e(1), e(2), e(3), e(4), e(5)]);
    assert_eq!(markers.single_path(e(5)), [e(5), e(4), e(3), e(2), e(1)]);
    assert!(markers.single_path(e(99)).is_empty());
}

#[test]
fn a_closed_loop_gives_every_marker_once() {
    let mut markers = chain(&[1, 2, 3]);
    // Close the loop: 3 -> 1, 1's back is 3.
    let mut m3 = *markers.get(e(3)).unwrap();
    m3.next = Some(e(1));
    markers.insert(e(3), m3);
    let mut m1 = *markers.get(e(1)).unwrap();
    m1.back = Some(e(3));
    markers.insert(e(1), m1);
    assert_eq!(markers.single_path(e(2)), [e(2), e(3), e(1)]);
}

#[test]
fn the_closest_marker_is_by_3d_distance_and_the_first_of_equals_wins() {
    let markers = chain(&[1, 2, 3]);
    assert_eq!(markers.closest(Vec3::new(14.0, 5.0, 0.0)), Some(e(2)));
    assert_eq!(
        markers.closest(Vec3::new(5.0, 0.0, 0.0)),
        Some(e(1)),
        "equidistant: the first"
    );
    // A height difference counts.
    assert_eq!(markers.closest(Vec3::new(20.0, 100.0, 0.0)), Some(e(3)));
    assert_eq!(Markers::new().closest(Vec3::ZERO), None);
    assert_eq!(markers.by_number(1002), Some(e(2)));
    assert_eq!(markers.by_number(7), None);
}

#[test]
fn the_path_length_is_the_segments_minus_one_metre_and_minus_one_when_invalid() {
    let markers = chain(&[1, 2, 3, 4]);
    // Three segments of 10 m, minus 1.0.
    assert_eq!(markers.path_length(e(1), e(4), true), 29.0);
    assert_eq!(markers.path_length(e(4), e(1), false), 29.0);
    assert_eq!(markers.path_length(e(2), e(2), true), 0.0);
    assert_eq!(
        markers.path_length(e(4), e(1), true),
        -1.0,
        "no next link beyond the end"
    );
    assert_eq!(markers.path_length(e(1), e(4), false), -1.0);
    // A pair under a metre apart reads negative.
    let mut close = chain(&[1, 2]);
    let mut m2 = *close.get(e(2)).unwrap();
    m2.position = Vec3::new(0.4, 0.0, 0.0);
    close.insert(e(2), m2);
    assert!(close.path_length(e(1), e(2), true) < 0.0);
    // A loop that never reaches `b` comes back to `a`: invalid.
    let mut looped = chain(&[1, 2, 3]);
    let mut m3 = *looped.get(e(3)).unwrap();
    m3.next = Some(e(1));
    looped.insert(e(3), m3);
    assert_eq!(looped.path_length(e(1), e(99), true), -1.0);
}
