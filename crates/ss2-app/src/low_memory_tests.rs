//! T03-138: the answer to the system's warning that memory is short.

use std::time::{Duration, Instant};

use ss2_platform_api::{AppHandler as _, LifecycleEvent, PlatformEvent};

use super::super::tests::app;
use super::*;

#[test]
fn it_is_answered_once_in_ten_seconds() {
    let mut low = LowMemory::default();
    let start = Instant::now();
    assert!(low.due(start), "the first warning is answered");
    assert!(!low.due(start + Duration::from_secs(1)));
    assert!(!low.due(start + Duration::from_millis(9_999)));
    assert!(
        low.due(start + AT_MOST_EVERY),
        "ten seconds on it is answered again"
    );
    assert!(
        !low.due(start + AT_MOST_EVERY + Duration::from_secs(5)),
        "counted from the last answer"
    );
}

#[test]
fn the_event_reaches_the_answer_and_a_second_one_at_once_is_not_answered() {
    let mut a = app();
    assert!(a.low_memory.given.is_none());
    a.event(PlatformEvent::Lifecycle(LifecycleEvent::LowMemory));
    assert_eq!(
        a.low_memory.given,
        Some(Given::default()),
        "no renderer: nothing to give back, but it was asked"
    );
    a.low_memory.given = Some(Given {
        loading_pictures: 7,
    });
    a.event(PlatformEvent::Lifecycle(LifecycleEvent::LowMemory));
    assert_eq!(
        a.low_memory.given,
        Some(Given {
            loading_pictures: 7
        }),
        "the second warning within ten seconds is left alone"
    );
}

#[test]
fn the_event_empties_the_loading_screens_pictures_and_they_come_back_by_prepare() {
    let _gpu = crate::test_frames::gpu_guard();
    let mut a = app();
    a.renderer = match ss2_render::Renderer::new_offscreen((64, 64)) {
        Ok(renderer) => Some(renderer),
        Err(e) => {
            eprintln!("SKIPPED (no GPU adapter): {e}");
            return;
        }
    };
    a.loading_screen
        .keep_small_pictures(a.renderer.as_mut().unwrap());
    let kept = a.loading_screen.kept_pictures();
    assert!(kept > 0);
    a.event(PlatformEvent::Lifecycle(LifecycleEvent::LowMemory));
    assert_eq!(a.loading_screen.kept_pictures(), 0);
    assert_eq!(
        a.low_memory.given.unwrap().loading_pictures,
        kept as u64 * 16
    );
    // A level that loads next asks for them again: without an install nothing can be read, and nothing breaks.
    a.loading_screen
        .prepare(a.renderer.as_mut().unwrap(), &a.levels, "1_1");
}
