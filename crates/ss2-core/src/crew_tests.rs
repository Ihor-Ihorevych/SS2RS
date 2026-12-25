use std::collections::BTreeSet;
use std::sync::atomic::AtomicUsize;
use std::thread::{current, sleep};
use std::time::{Duration, Instant};

use super::*;

/// A list whose earlier items take longer, as `(item, made)` in the order they were taken.
fn taken(helpers: usize, window: usize, items: usize) -> Vec<(usize, usize)> {
    let items: Vec<usize> = (0..items).collect();
    let mut out = Vec::new();
    Crew::new(helpers).scope(|| {
        in_order(
            &items,
            window,
            |n| {
                sleep(Duration::from_micros(((37 - n % 37) * 20) as u64));
                n * n
            },
            |n, made| out.push((*n, made)),
        );
    });
    out
}

#[test]
fn what_is_taken_and_its_order_do_not_depend_on_the_helpers() {
    let alone: Vec<_> = (0..80).map(|n| (n, n * n)).collect();
    for helpers in [0, 1, 3, 6] {
        for window in [0, 1, 4, KEPT] {
            assert_eq!(
                taken(helpers, window, 80),
                alone,
                "{helpers} helpers, window {window}"
            );
        }
    }
    assert!(taken(3, KEPT, 0).is_empty());
    assert_eq!(taken(3, KEPT, 1), [(0, 0)]);
}

#[test]
fn the_helpers_make_and_the_loading_thread_takes() {
    let me = current().id();
    let makers = Mutex::new(BTreeSet::new());
    let items: Vec<usize> = (0..12).collect();
    Crew::new(2).scope(|| {
        in_order(
            &items,
            KEPT,
            |_| {
                makers
                    .lock()
                    .unwrap()
                    .insert(format!("{:?}", current().id()));
                sleep(Duration::from_millis(5));
            },
            |_, ()| assert_eq!(current().id(), me),
        );
    });
    let makers = makers.into_inner().unwrap();
    assert_eq!(makers.len(), 3, "two helpers and the loading thread");
    assert!(makers.contains(&format!("{me:?}")));
}

#[test]
fn outside_a_load_and_on_a_helper_there_are_no_helpers() {
    let me = current().id();
    in_order(
        &[1, 2, 3],
        KEPT,
        |_| current().id(),
        |_, by| assert_eq!(by, me),
    );
    Crew::new(3).scope(|| {
        in_order(
            &[1, 2, 3, 4],
            KEPT,
            |_| {
                let mine = current().id();
                in_order(
                    &[1, 2, 3],
                    KEPT,
                    |_| current().id(),
                    |_, by| assert_eq!(by, mine),
                );
            },
            |_, ()| {},
        );
    });
    assert_eq!(Crew::current().helpers, 0, "the scope is over");
}

#[test]
fn no_more_than_the_window_waits() {
    let items: Vec<usize> = (0..60).collect();
    let (made, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let mut taken = 0;
    Crew::new(4).scope(|| {
        in_order(
            &items,
            3,
            |_| {
                made.fetch_add(1, Ordering::SeqCst);
            },
            |_, ()| {
                sleep(Duration::from_millis(1));
                most.fetch_max(made.load(Ordering::SeqCst) - taken, Ordering::SeqCst);
                taken += 1;
            },
        );
    });
    assert_eq!(taken, 60);
    let most = most.into_inner();
    assert!(most <= 3, "{most} were made and not taken");
}

#[test]
fn an_item_that_panics_on_a_helper_is_made_by_the_loading_thread_in_its_turn() {
    let me = current().id();
    let items: Vec<usize> = (0..20).collect();
    let mut taken = Vec::new();
    Crew::new(3).scope(|| {
        in_order(
            &items,
            KEPT,
            |n| {
                sleep(Duration::from_millis(1));
                assert!(n % 5 != 3 || current().id() == me, "not on a helper");
                *n
            },
            |_, n| taken.push(n),
        );
    });
    assert_eq!(taken, items);
}

#[test]
fn an_item_that_always_panics_ends_the_load_after_the_items_before_it() {
    let items: Vec<usize> = (0..20).collect();
    let mut taken = Vec::new();
    let ended = catch_unwind(AssertUnwindSafe(|| {
        Crew::new(3).scope(|| {
            in_order(
                &items,
                KEPT,
                |n| {
                    assert!(*n != 7, "a broken file");
                    *n
                },
                |_, n| taken.push(n),
            );
        });
    }));
    let why = ended.expect_err("the panic comes through");
    assert_eq!(crate::crash::payload_message(&*why), "a broken file");
    assert_eq!(taken, (0..7).collect::<Vec<_>>());
    stop_if_given_up();
    assert_eq!(Crew::current().helpers, 0, "the thread's crew is put back");
}

#[test]
fn a_load_that_is_given_up_stops_after_the_items_in_hand() {
    let crew = Crew::new(3);
    let items: Vec<usize> = (0..10_000).collect();
    let begun = Arc::new(AtomicUsize::new(0));
    let (theirs, counted) = (crew.clone(), Arc::clone(&begun));
    let load = std::thread::spawn(move || {
        let mut taken = 0;
        let end = theirs.run(|| {
            in_order(
                &items,
                KEPT,
                |_| {
                    counted.fetch_add(1, Ordering::SeqCst);
                    sleep(Duration::from_millis(2));
                },
                |_, ()| taken += 1,
            );
        });
        (taken, end)
    });
    while begun.load(Ordering::SeqCst) < 8 {
        sleep(Duration::from_millis(1));
    }
    let at = Instant::now();
    crew.give_up();
    let so_far = begun.load(Ordering::SeqCst);
    let (taken, end) = load.join().unwrap();
    assert_eq!(end, Err(GivenUp), "nothing after the list runs");
    assert!(taken < 10_000);
    // The scope has joined the helpers: no thread is left that could begin another.
    let after = begun.load(Ordering::SeqCst);
    assert!(after <= so_far + 4, "{so_far} begun, then {after}");
    assert!(at.elapsed() < Duration::from_secs(2));
    // Without helpers too.
    let crew = Crew::new(0);
    let mut taken = 0;
    let end = crew.run(|| {
        in_order(
            &[1, 2, 3],
            KEPT,
            |n| *n,
            |n, _| {
                taken += 1;
                if *n == 2 {
                    crew.give_up();
                }
            },
        );
    });
    assert_eq!((taken, end), (2, Err(GivenUp)));
    // Between two lists; and a load that came to its end is there all the same.
    assert_eq!(crew.run(stop_if_given_up), Err(GivenUp));
    assert_eq!(crew.run(|| 5), Ok(5));
    // Beside another step.
    let crew = Crew::new(2);
    crew.give_up();
    assert_eq!(crew.run(|| both(stop_if_given_up, || ())), Err(GivenUp));
}

#[test]
fn what_a_load_shared_goes_with_its_end_though_its_crew_is_still_held() {
    let crew = Crew::new(1);
    let shared = crew.run(|| Arc::downgrade(&once("number", "one", || 1)));
    assert!(shared.unwrap().upgrade().is_none());
    let shared = crew.scope(|| Arc::downgrade(&once("number", "one", || 1)));
    assert!(shared.upgrade().is_some(), "a part of a load ends no load");
}

#[test]
fn a_thing_many_ask_for_is_made_once_for_a_load() {
    let made = AtomicUsize::new(0);
    let ask = |key: &str| {
        once("number", key, || {
            made.fetch_add(1, Ordering::SeqCst);
            sleep(Duration::from_millis(5));
            key.len()
        })
    };
    let crew = Crew::new(3);
    let mut answers = Vec::new();
    crew.scope(|| {
        in_order(
            &["a", "bb", "a", "a", "bb", "ccc", "a"],
            KEPT,
            |key| *ask(key),
            |_, n| answers.push(n),
        );
        assert_eq!(*ask("a"), 1);
        // The same key of another kind is another thing.
        assert_eq!(*once("text", "a", || "one".to_owned()), "one");
        // One name for two types costs a second making and nothing else.
        assert_eq!(*once("number", "a", || "one".to_owned()), "one");
    });
    assert_eq!(answers, [1, 2, 1, 1, 2, 3, 1]);
    assert_eq!(made.load(Ordering::SeqCst), 3);
    // Another load, and code outside any, makes its own.
    Crew::new(0).scope(|| ask("a"));
    ask("a");
    ask("a");
    assert_eq!(made.load(Ordering::SeqCst), 6);
}

#[test]
fn a_thing_whose_making_panics_is_made_by_the_next_who_asks() {
    Crew::new(0).scope(|| {
        let broken = catch_unwind(|| once::<usize>("number", "a", || panic!("a broken file")));
        assert!(broken.is_err());
        assert_eq!(*once("number", "a", || 7usize), 7);
    });
}

#[test]
fn both_run_side_by_side_with_what_is_left_of_the_crew() {
    let crew = Crew::new(1);
    let here = std::thread::current().id();
    // Neither can end before the other has begun.
    let meet = std::sync::Barrier::new(2);
    let (aside, stayed) = crew.scope(|| {
        both(
            || {
                meet.wait();
                (std::thread::current().id(), has_helpers())
            },
            || {
                meet.wait();
                (std::thread::current().id(), has_helpers())
            },
        )
    });
    assert!(aside.0 != here && !aside.1);
    assert_eq!(stayed, (here, false), "the only helper is at the other");
    assert!(crew.scope(has_helpers), "and is back after it");
}

#[test]
fn both_run_one_after_the_other_without_helpers() {
    let log = Mutex::new(Vec::new());
    let say = |what| log.lock().unwrap().push(what);
    both(|| say("aside"), || say("here"));
    Crew::new(0).scope(|| both(|| say("aside"), || say("here")));
    assert_eq!(*log.lock().unwrap(), ["aside", "here", "aside", "here"]);
}

#[test]
fn a_panic_beside_a_step_ends_the_load_with_its_message() {
    for helpers in [0, 2] {
        let mut done = false;
        let load = || Crew::new(helpers).scope(|| both(|| panic!("no such file"), || done = true));
        let panic = catch_unwind(AssertUnwindSafe(load)).unwrap_err();
        assert_eq!(panic.downcast_ref::<&str>(), Some(&"no such file"));
        assert_eq!(done, helpers > 0);
    }
}
