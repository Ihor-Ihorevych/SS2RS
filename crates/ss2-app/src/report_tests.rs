use super::*;
use std::time::Duration;

/// The logs of a game that was started before.
fn logs() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("crashes")).unwrap();
    std::fs::write(
        dir.path().join("ss2-app.log"),
        "GPU: Mali\nlevel 1_1 loaded\n",
    )
    .unwrap();
    std::fs::write(dir.path().join(TOLD_FILE), "0").unwrap();
    dir
}

fn now_ms() -> u64 {
    millis(SystemTime::now())
}

fn end(kind: EndKind, at_ms: u64) -> LastEnd {
    LastEnd {
        kind,
        at_ms,
        detail: "crash".into(),
        trace: Vec::new(),
    }
}

/// The game closes itself by killing its process, and the system empties the background all day: neither is a fault.
#[test]
fn only_a_fault_counts_as_one() {
    assert_eq!(EndKind::of(4, 100), Some(EndKind::Crash));
    assert_eq!(EndKind::of(5, 100), Some(EndKind::Crash));
    assert_eq!(EndKind::of(6, 100), Some(EndKind::NotResponding));
    assert_eq!(EndKind::of(3, 100), Some(EndKind::OutOfMemory));
    assert_eq!(EndKind::of(3, 400), None, "closed in the background");
    for ordinary in [0, 1, 2, 8, 9, 10, 11, 12, 13, 14, 15, 16] {
        assert_eq!(EndKind::of(ordinary, 100), None, "{ordinary}");
    }
}

#[test]
fn the_helpers_answer_is_read_and_nonsense_is_no_fault() {
    let read = LastEnd::parse("5\t100\t1798416000000\tcrash in\tlibGLES_mali.so").unwrap();
    assert_eq!(read.kind, EndKind::Crash);
    assert_eq!(read.at_ms, 1_798_416_000_000);
    assert_eq!(read.detail, "crash in\tlibGLES_mali.so");
    assert!(
        LastEnd::parse("5\t100\t1798416000000").is_some(),
        "no words"
    );
    for none in [
        "",
        "5",
        "5\t100",
        "x\t100\t5\t",
        "2\t100\t5\tkilled",
        "5\t100\t-1\t",
    ] {
        assert_eq!(LastEnd::parse(none), None, "{none:?}");
    }
}

#[test]
fn a_run_that_ended_well_asks_nothing() {
    let dir = logs();
    assert_eq!(last_trouble(dir.path(), None, "Phone"), None);
    assert_eq!(told_until(dir.path()), Some(0));
}

/// T03-132: a crash of the version before, weeks old perhaps, is not what "the last time" was; the next one is told.
#[test]
fn the_first_start_that_can_tell_leaves_what_was_before_it() {
    let dir = logs();
    std::fs::remove_file(dir.path().join(TOLD_FILE)).unwrap();
    std::fs::write(dir.path().join("crashes/crash-1.txt"), "Panic: old").unwrap();
    let old = end(EndKind::Crash, now_ms() - 1000);
    assert_eq!(last_trouble(dir.path(), Some(old), "Phone"), None);
    let new = end(EndKind::Crash, now_ms() + 1000);
    let told = last_trouble(dir.path(), Some(new), "Phone").unwrap();
    assert!(!told.report.contains("Panic: old"), "{}", told.report);
    // The very first start of all: there is no folder yet, and the crash of that run is told all the same.
    let never = dir.path().join("SS2RS/logs");
    assert_eq!(last_trouble(&never, None, "Phone"), None);
    let new = end(EndKind::Crash, now_ms() + 1000);
    assert!(last_trouble(&never, Some(new), "Phone").is_some());
}

#[test]
fn a_crash_is_told_once_with_the_phone_and_the_log() {
    let dir = logs();
    let mut crash = end(EndKind::Crash, now_ms() - 1000);
    crash.trace = b"\x0a\x04\x00signal 11\x12\x01libGLES_mali.so\x00ab\x00".to_vec();
    let told = last_trouble(dir.path(), Some(crash.clone()), "Poco X6, Android 14").unwrap();
    assert!(
        told.message.starts_with("SS2RS crashed"),
        "{}",
        told.message
    );
    assert!(told.message.contains("t.me/fd_rep"), "{}", told.message);
    for part in [
        env!("CARGO_PKG_VERSION"),
        "Poco X6, Android 14",
        "signal 11\nlibGLES_mali.so\n",
        "GPU: Mali\nlevel 1_1 loaded",
    ] {
        assert!(told.report.contains(part), "{part}: {}", told.report);
    }
    assert_eq!(last_trouble(dir.path(), Some(crash), "Poco"), None, "again");
    let next = end(EndKind::NotResponding, now_ms() + 5000);
    assert!(
        last_trouble(dir.path(), Some(next), "Poco").is_some(),
        "a new one"
    );
}

/// Android 8 to 10 keep no record of how an app ended; a panic of ours leaves its own report on all of them.
#[test]
fn a_crash_report_of_ours_is_enough() {
    let dir = logs();
    let crash = dir.path().join("crashes/crash-1.txt");
    std::fs::write(&crash, "Panic: index out of bounds").unwrap();
    std::fs::write(dir.path().join("crashes/notes.txt"), "not ours").unwrap();
    let told = last_trouble(dir.path(), None, "Phone").unwrap();
    assert!(
        told.report.contains("index out of bounds"),
        "{}",
        told.report
    );
    assert!(!told.report.contains("not ours"));
    assert_eq!(last_trouble(dir.path(), None, "Phone"), None, "again");
}

#[test]
fn what_is_told_at_the_end_of_a_run_is_not_told_at_the_next_start() {
    let dir = logs();
    std::fs::write(dir.path().join("crashes/crash-1.txt"), "Panic: here").unwrap();
    let told = this_trouble(dir.path(), "Phone");
    assert!(told.report.contains("Panic: here"), "{}", told.report);
    assert!(told.message.contains("report"), "{}", told.message);
    assert_eq!(last_trouble(dir.path(), None, "Phone"), None);
}

/// A black or slow picture leaves no fault behind; the player asks for the report themselves (T03-123).
#[test]
fn a_report_can_be_asked_for_at_any_time() {
    let dir = logs();
    std::fs::write(
        dir.path().join("ss2-app.1.log"),
        "frame time: 90 ms from 91.10.2.3",
    )
    .unwrap();
    for _ in 0..2 {
        let asked = on_request(dir.path(), "Poco X6");
        for part in ["Poco X6", "GPU: Mali", "frame time: 90 ms from <address>"] {
            assert!(asked.report.contains(part), "{part}: {}", asked.report);
        }
        assert!(asked.message.len() < 450, "{}", asked.message.len());
    }
    assert_eq!(told_until(dir.path()), Some(0), "nothing was told");
    std::fs::remove_file(dir.path().join("ss2-app.1.log")).unwrap();
    let first = on_request(dir.path(), "Poco X6");
    assert!(!first.report.contains("log before"), "{}", first.report);
}

/// Without a place for the note the question would come at every start.
#[test]
fn a_fault_that_cannot_be_noted_is_not_told() {
    let dir = logs();
    std::fs::remove_file(dir.path().join(TOLD_FILE)).unwrap();
    std::fs::create_dir(dir.path().join(TOLD_FILE)).unwrap();
    let crash = end(EndKind::Crash, now_ms());
    assert_eq!(last_trouble(dir.path(), Some(crash), "Phone"), None);
}

#[test]
fn addresses_are_left_out_and_nothing_else() {
    let log = "joining 192.168.1.5:25600, tcp://4.tcp.eu.ngrok.io:12345 or [2001:db8::1]:25600.\n\
               by fe80::1%wlan0 from 91.10.2.3. 02:07:01.5 ss2_app::coop_app: v0.1.2 at 0.0.0.0:0, 127.0.0.1:7";
    assert_eq!(
        without_addresses(log),
        "joining <address>, <address> or <address>.\n\
         by <address>%wlan0 from <address>. 02:07:01.5 ss2_app::coop_app: v0.1.2 at 0.0.0.0:0, 127.0.0.1:7"
    );
    let dir = logs();
    std::fs::write(dir.path().join("ss2-app.log"), "host 91.10.2.3:25600 é").unwrap();
    let told = last_trouble(dir.path(), Some(end(EndKind::Crash, now_ms())), "Phone").unwrap();
    for text in [&told.report, &told.brief, &told.message] {
        assert!(!text.contains("91.10"), "{text}");
    }
    assert!(told.report.contains("host <address> é"), "{}", told.report);
}

#[test]
fn a_long_log_keeps_its_start_and_its_end() {
    let line = |n: usize| format!("line {n} äöü\n");
    let long: String = (0..50_000).map(line).collect();
    let cut = ends_of(&long, LOG_HEAD, LOG_TAIL);
    assert!(cut.len() < LOG_HEAD + LOG_TAIL + 100, "{}", cut.len());
    assert!(cut.starts_with("line 0 äöü\nline 1 "));
    assert!(cut.ends_with("line 49999 äöü\n"));
    assert!(cut.contains(" KB left out ...]\nline "), "whole lines");
    assert_eq!(ends_of("short", 10, 10), "short");
    // One endless line is cut all the same.
    assert!(ends_of(&"ü".repeat(4000), 101, 101).len() < 300);

    let dir = logs();
    std::fs::write(dir.path().join("ss2-app.log"), &long).unwrap();
    let told = last_trouble(dir.path(), Some(end(EndKind::Crash, now_ms())), "Phone").unwrap();
    assert!(told.brief.len() < 4000, "a message: {}", told.brief.len());
    assert!(
        told.brief.starts_with("SS2RS report\nVersion:"),
        "{}",
        told.brief
    );
}

#[test]
fn only_so_much_of_a_record_is_read() {
    let record = [b"abcdefgh".as_slice(), &[0]].concat().repeat(1000);
    let text = readable(&record, 100);
    assert!(text.len() <= 100 + 12, "{}", text.len());
    assert!(text.lines().all(|l| l == "abcdefgh"), "{text}");
}

/// The phone's message has no more words than a dialog shows without scrolling far.
#[test]
fn the_messages_are_short() {
    for kind in [EndKind::Crash, EndKind::NotResponding, EndKind::OutOfMemory] {
        let dir = logs();
        let at = SystemTime::now() + Duration::from_secs(1);
        let told = last_trouble(dir.path(), Some(end(kind, millis(at))), "Phone").unwrap();
        assert!(
            told.message.len() < 450,
            "{}: {}",
            told.message.len(),
            told.message
        );
    }
}

/// T10-214: the dialog speaks the player's language, the report stays in ours; the Java side cuts the words at the line breaks.
#[test]
fn the_dialog_is_in_the_players_language_and_the_report_in_english() {
    let dir = logs();
    for (language, asks, sends) in [
        ("deu", "Möchtest du einen Bericht senden", "Bericht senden"),
        ("rus", "Отправить отчет, чтобы", "Отправить отчет"),
    ] {
        let words = ss2_ui::l10n::own_table(language);
        for said in [
            "SS2RS crashed the last time you played.",
            "SS2RS stopped responding the last time you played.",
            "The phone ran out of memory the last time you played, and Android closed SS2RS. Lower the Texture detail in the \
             video options: that helps.",
            "Something went wrong in SS2RS the last time you played.",
        ] {
            let shown = say(&words, said);
            assert_ne!(shown, said);
            let told = trouble(said, &shown, &words, dir.path(), None, None, "Poco");
            assert!(told.message.starts_with(&*shown), "{}", told.message);
            assert!(told.message.contains(asks), "{}", told.message);
            assert!(told.message.contains("t.me/fd_rep"), "{}", told.message);
            assert!(told.report.contains(said), "{}", told.report);
        }
        let asked = on_request(dir.path(), "Poco").message;
        assert_ne!(say(&words, &asked), asked);
        for close in ["Not now", "Close", "Back"] {
            let all = dialog_words_in(&words, close);
            let all: Vec<&str> = all.split('\n').collect();
            assert_eq!(all.len(), 6, "{all:?}");
            assert!(all[0] != close && all[1] == sends, "{all:?}");
        }
    }
    assert!(dialog_words("Close").starts_with("Close\nSend report\nOpen the group\n"));
}
