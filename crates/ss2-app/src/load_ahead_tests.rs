use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use ss2_vfs::MemoryVfs;

use super::*;

fn empty() -> Arc<dyn Vfs> {
    Arc::new(MemoryVfs::new())
}

/// Wait for `done` to hold, at most ten seconds.
fn until(done: impl Fn() -> bool) {
    let by = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < by, "never happened");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The step `key` once a worker has read it.
fn ready(ahead: &LoadAhead, key: &str) -> Prepared {
    until(|| ahead.done(key));
    match ahead.take(key, Duration::from_secs(10)) {
        Take::Ready(prepared) => prepared,
        Take::Nothing => panic!("{key}: nothing"),
        Take::Pending => panic!("{key}: still pending"),
    }
}

#[test]
fn what_a_plan_made_is_found_by_the_step_once() {
    let ahead = LoadAhead::start(empty(), 2).unwrap();
    ahead.submit(
        "a".into(),
        Box::new(|_, out| {
            out.put("number", "x", 7_u32);
            out.put("text", "x", "seven".to_owned());
        }),
    );
    let prepared = ready(&ahead, "a");
    assert_eq!(prepared.len(), 2);
    let ((number, again, text, other), used) = prepared.scope(|| {
        (
            taken::<u32>("number", "x"),
            taken::<u32>("number", "x"),
            taken::<String>("text", "x"),
            // The same name for another thing, or another name, finds nothing.
            taken::<String>("number", "x").or(taken::<String>("text", "y")),
        )
    });
    assert_eq!(number, Some(7));
    assert_eq!(again, None, "taken once");
    assert_eq!(text.as_deref(), Some("seven"));
    assert_eq!(other, None);
    assert_eq!(used, Used { hits: 2, left: 0 });
    // Outside a step nothing is found, and nothing is left behind by it.
    assert_eq!(taken::<u32>("number", "x"), None);
}

#[test]
fn a_step_that_was_not_planned_makes_its_own() {
    let ahead = LoadAhead::start(empty(), 1).unwrap();
    assert!(matches!(
        ahead.take("nothing planned", Duration::ZERO),
        Take::Nothing
    ));
    let value = memo("number", "none", || 3_u32);
    assert_eq!(value, 3);
}

#[test]
fn the_workers_stay_within_the_window_and_go_on_as_the_main_thread_does() {
    let ran = Arc::new(AtomicUsize::new(0));
    let ahead = LoadAhead::start(empty(), 3).unwrap();
    for n in 0..WINDOW * 3 {
        let ran = Arc::clone(&ran);
        ahead.submit(
            format!("step {n}"),
            Box::new(move |_, out| {
                ran.fetch_add(1, Ordering::SeqCst);
                out.put("n", "n", n);
            }),
        );
    }
    until(|| ran.load(Ordering::SeqCst) > WINDOW);
    std::thread::sleep(Duration::from_millis(100));
    let first = ran.load(Ordering::SeqCst);
    assert!(
        first <= WINDOW + 1,
        "{first} steps ran ahead, the window is {WINDOW}"
    );
    // The main thread takes them in order: the window moves. One that no worker had begun is the main thread's own.
    let mut stolen = 0;
    for n in 0..WINDOW * 3 {
        match ahead.take(&format!("step {n}"), Duration::from_secs(10)) {
            Take::Ready(mut prepared) => assert_eq!(prepared.take::<usize>("n", "n"), Some(n)),
            Take::Nothing => stolen += 1,
            Take::Pending => panic!("step {n} never finished"),
        }
        if n == WINDOW {
            until(|| ran.load(Ordering::SeqCst) > first + 4);
        }
    }
    // Each ran once, or was the main thread's.
    until(|| ran.load(Ordering::SeqCst) + stolen == WINDOW * 3);
    assert_eq!(ahead.pending(), 0);
}

#[test]
fn a_plan_that_panics_leaves_its_step_to_the_main_thread_and_the_others_go_on() {
    let ahead = LoadAhead::start(empty(), 1).unwrap();
    ahead.submit("bad".into(), Box::new(|_, _| panic!("a broken file")));
    ahead.submit("good".into(), Box::new(|_, out| out.put("n", "n", 1_u8)));
    until(|| ahead.done("bad"));
    assert!(matches!(
        ahead.take("bad", Duration::from_secs(10)),
        Take::Nothing
    ));
    assert_eq!(ready(&ahead, "good").len(), 1);
    // The worker is still there for more.
    assert_eq!(ahead.live(), 1);
    ahead.submit("later".into(), Box::new(|_, out| out.put("n", "n", 2_u8)));
    assert_eq!(ready(&ahead, "later").len(), 1);
}

#[test]
fn a_step_no_worker_has_begun_is_taken_over() {
    // The only worker is busy with the first step: the second is the main thread's.
    let (stop, hold) = channel::<()>();
    let (begun, began) = channel::<()>();
    let ahead = LoadAhead::start(empty(), 1).unwrap();
    ahead.submit(
        "slow".into(),
        Box::new(move |_, _| {
            begun.send(()).unwrap();
            let _ = hold.recv_timeout(Duration::from_secs(10));
        }),
    );
    ahead.submit("next".into(), Box::new(|_, out| out.put("n", "n", 1_u8)));
    began.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(matches!(
        ahead.take("next", Duration::from_millis(500)),
        Take::Nothing
    ));
    // The one that is being read is waited for, not for ever.
    let at = Instant::now();
    assert!(matches!(
        ahead.take("slow", Duration::from_millis(60)),
        Take::Pending
    ));
    assert!(at.elapsed() < Duration::from_secs(5));
    // And can be given up, then the step is the main thread's.
    ahead.abandon("slow");
    assert!(matches!(ahead.take("slow", Duration::ZERO), Take::Nothing));
    stop.send(()).unwrap();
    // Taken over, the step is not made by a worker later either.
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(ahead.pending(), 0);
}

#[test]
fn a_step_asked_for_twice_is_read_once() {
    let ran = Arc::new(AtomicUsize::new(0));
    let ahead = LoadAhead::start(empty(), 2).unwrap();
    for _ in 0..3 {
        let ran = Arc::clone(&ran);
        ahead.submit(
            "same".into(),
            Box::new(move |_, _| {
                ran.fetch_add(1, Ordering::SeqCst);
            }),
        );
    }
    ready(&ahead, "same");
    assert!(matches!(ahead.take("same", Duration::ZERO), Take::Nothing));
    assert_eq!(ran.load(Ordering::SeqCst), 1);
}

#[test]
fn dropping_it_ends_the_workers_even_in_the_middle_of_a_step() {
    let (stop, hold) = channel::<()>();
    let (begun, began) = channel::<()>();
    let ahead = LoadAhead::start(empty(), 3).unwrap();
    let live = ahead.counter();
    assert_eq!(live(), 3);
    ahead.submit(
        "slow".into(),
        Box::new(move |_, _| {
            begun.send(()).unwrap();
            let _ = hold.recv_timeout(Duration::from_secs(10));
        }),
    );
    for n in 0..10 {
        ahead.submit(format!("more {n}"), Box::new(|_, _| {}));
    }
    began.recv_timeout(Duration::from_secs(10)).unwrap();
    drop(ahead);
    // The two that were idle end at once; the third when its step does.
    until(|| live() == 1);
    stop.send(()).unwrap();
    until(|| live() == 0);
}

#[test]
fn nothing_starts_without_workers() {
    assert!(LoadAhead::start(empty(), 0).is_none());
}

#[test]
fn the_number_of_workers_is_kept_in_bounds() {
    let n = worker_count();
    assert!(n <= MOST_WORKERS);
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    if std::env::var_os(WORKERS_ENV).is_none() && cores >= 2 {
        assert!(n >= 1);
        assert!(n <= cores.saturating_sub(1).max(1), "{n} of {cores} cores");
    }
}

#[test]
fn names_that_differ_in_case_and_slashes_are_one() {
    assert_eq!(key_of("Content\\Models\\A.MDL"), "content/models/a.mdl");
}

/// A model made by a plan and one made by the step are the same, and the first is not made again.
#[test]
fn a_model_read_ahead_is_the_model_the_step_would_read() {
    let dir = ss2_testkit::require_game_data!();
    let vfs: Arc<dyn Vfs> = Arc::new(ss2_vfs::mount_install(&dir).unwrap());
    let path = "Content/SeriousSam2/Models/Weapons/Colt/Colt.mdl";
    let Ok(vpath) = VfsPath::new(path) else {
        return;
    };
    if vfs.stat(&vpath).is_err() {
        return;
    }
    let direct = standalone(vfs.as_ref(), &vpath).unwrap();
    let ahead = LoadAhead::start(Arc::clone(&vfs), 2).unwrap();
    ahead.submit(
        "colt".into(),
        Box::new(move |vfs, out| plan_standalone(vfs, path, out)),
    );
    let prepared = ready(&ahead, "colt");
    assert_eq!(prepared.len(), 1);
    let (found, used) = prepared.scope(|| standalone(vfs.as_ref(), &vpath).unwrap());
    assert_eq!(used.hits, 1);
    assert!(found == direct, "the plan's model differs from the step's");
}
