//! The import flow with a fake picker, fake sources and a real temporary destination folder.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use ss2_import::fake::FakeSource;
use ss2_import::fs::{UNFINISHED_MARKER, UPDATE_MARKER};
use ss2_ui::geometry::{Rect, Vec2};

use super::*;

/// A picker that answers what the test says; counts the picks.
struct TestBackend {
    state: Mutex<PickState>,
    next: Mutex<Option<Arc<dyn SourceTree>>>,
    remembered: Option<Arc<dyn SourceTree>>,
    picks: Mutex<u32>,
    fail_to_open: bool,
}

impl TestBackend {
    fn new(next: Option<FakeSource>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(PickState::Idle),
            next: Mutex::new(next.map(|s| Arc::new(s) as Arc<dyn SourceTree>)),
            remembered: None,
            picks: Mutex::new(0),
            fail_to_open: false,
        })
    }
}

impl Backend for TestBackend {
    fn start_pick(&self) -> Result<(), String> {
        if self.fail_to_open {
            return Err("no activity".into());
        }
        *self.picks.lock().unwrap() += 1;
        *self.state.lock().unwrap() = match self.next.lock().unwrap().clone() {
            Some(source) => PickState::Picked(source),
            None => PickState::Cancelled,
        };
        Ok(())
    }

    fn poll_pick(&self) -> PickState {
        std::mem::replace(&mut *self.state.lock().unwrap(), PickState::Idle)
    }

    fn remembered(&self) -> Option<Arc<dyn SourceTree>> {
        self.remembered.clone()
    }

    fn free_space(&self, _dir: &Path) -> Option<u64> {
        None
    }
}

fn install() -> FakeSource {
    let mut s = FakeSource::new("Serious Sam 2");
    s.file("All_PC_01.gro", 1_500_000);
    s.file("Patch_02_068.gro", 20);
    s.file("Bin/Engine.dll", 5);
    s.file("Content/Mod/x.gro", 5);
    s
}

fn accepting() -> Validator {
    Arc::new(|dir: &Path| Verdict {
        usable: dir.join("All_PC_01.gro").is_file(),
        headline: "Serious Sam 2 found: the install looks complete".into(),
        lines: Vec::new(),
        damaged: Vec::new(),
    })
}

fn flow_with(backend: Arc<TestBackend>, dir: &Path, validator: Validator) -> ImportFlow {
    let setup = Setup {
        backend,
        dest: dir.join("game-data"),
    };
    ImportFlow::new(&setup, Some("First run".into()), true, validator)
}

fn center(r: Rect) -> Vec2 {
    Vec2 {
        x: r.x + r.w / 2.0,
        y: r.y + r.h / 2.0,
    }
}

fn tap(flow: &mut ImportFlow, label: &str) -> FlowEvent {
    let rect = flow
        .screen()
        .buttons()
        .into_iter()
        .find(|(l, _)| *l == label)
        .unwrap_or_else(|| panic!("no button {label} on {:?}", flow.screen().view()))
        .1;
    flow.handle(UiInput::PointerPressed(center(rect)));
    flow.handle(UiInput::PointerReleased(center(rect)))
}

/// Poll until the flow says something or settles on a failure screen, or on the page that names the mods that were not copied and waits
/// for a tap (T03-150).
fn settle(flow: &mut ImportFlow) -> FlowEvent {
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let event = flow.poll();
        if event != FlowEvent::None
            || matches!(
                flow.screen().view(),
                ImportView::Failed { .. } | ImportView::Done
            )
        {
            return event;
        }
        assert!(
            Instant::now() < until,
            "stuck on {:?}",
            flow.screen().view()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_whole_import_from_a_tap_to_an_accepted_folder() {
    let dir = tempfile::tempdir().unwrap();
    let backend = TestBackend::new(Some(install()));
    let mut flow = flow_with(backend.clone(), dir.path(), accepting());
    assert!(matches!(flow.screen().view(), ImportView::Welcome { .. }));
    assert_eq!(tap(&mut flow, "Choose game folder"), FlowEvent::None);
    assert_eq!(*flow.screen().view(), ImportView::Picking);
    let event = settle(&mut flow);
    assert_eq!(event, FlowEvent::Accepted(dir.path().join("game-data")));
    assert_eq!(*flow.screen().view(), ImportView::Done);
    let out = dir.path().join("game-data");
    assert_eq!(
        std::fs::metadata(out.join("All_PC_01.gro")).unwrap().len(),
        1_500_000
    );
    assert!(out.join("Patch_02_068.gro").is_file());
    // The mod of the install comes with it (T03-061); the programs do not.
    assert_eq!(
        std::fs::read(out.join("Content/Mod/x.gro")).unwrap().len(),
        5
    );
    assert!(!out.join("Bin").exists());
}

#[test]
fn a_mod_with_program_code_is_named_on_the_progress_page_and_not_copied() {
    let dir = tempfile::tempdir().unwrap();
    let mut source = install();
    source.text_file("Content/Native.mod", "MODULES = NativeGame ;");
    source.file("Content/Native/Native.gro", 60_000);
    let backend = TestBackend::new(Some(source));
    let mut flow = flow_with(backend, dir.path(), accepting());
    tap(&mut flow, "Choose game folder");
    let mut seen_note = None;
    let until = Instant::now() + Duration::from_secs(30);
    while Instant::now() < until {
        let event = flow.poll();
        if let ImportView::Copying(view) = flow.screen().view() {
            seen_note = view.note.clone().or(seen_note);
        }
        // The mod that was left behind is named on the page that ends the copy, which waits for a tap (T03-150).
        if matches!(flow.screen().view(), ImportView::Done) {
            assert_eq!(event, FlowEvent::None);
            assert_eq!(
                tap(&mut flow, "Go on"),
                FlowEvent::Accepted(dir.path().join("game-data"))
            );
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let out = dir.path().join("game-data");
    assert!(out.join("Content/Mod/x.gro").is_file());
    assert!(!out.join("Content/Native").exists() && !out.join("Content/Native.mod").exists());
    if let Some(note) = seen_note {
        assert!(
            note.contains("Native (a mod that needs program code this game cannot run)"),
            "{note}"
        );
    }
}

#[test]
fn the_progress_screen_says_what_is_left_behind() {
    let dir = tempfile::tempdir().unwrap();
    let mut source = install();
    source.file("Zzz/big.gro", 1);
    let backend = TestBackend::new(Some(source));
    // The validator waits, so the flow stays on the copy long enough to be looked at... it does not need to: the
    // note is kept in the stage; look at the plan text directly.
    let mut flow = flow_with(backend, dir.path(), accepting());
    tap(&mut flow, "Choose game folder");
    let mut seen_note = None;
    let until = Instant::now() + Duration::from_secs(30);
    while Instant::now() < until {
        let event = flow.poll();
        if let ImportView::Copying(view) = flow.screen().view() {
            seen_note = view.note.clone().or(seen_note);
        }
        if event != FlowEvent::None {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    // The copy may be over before the first poll sees it; when the note was seen it must name what was skipped.
    if let Some(note) = seen_note {
        assert!(
            note.contains("Bin (the original's Windows programs)"),
            "{note}"
        );
        assert!(note.contains("Content"), "{note}");
    }
}

#[test]
fn a_folder_that_is_not_the_game_fails_without_a_retry() {
    let dir = tempfile::tempdir().unwrap();
    let mut photos = FakeSource::new("Pictures");
    photos.file("a.jpg", 5);
    let mut flow = flow_with(TestBackend::new(Some(photos)), dir.path(), accepting());
    tap(&mut flow, "Choose game folder");
    assert_eq!(settle(&mut flow), FlowEvent::None);
    match flow.screen().view() {
        ImportView::Failed {
            message, can_retry, ..
        } => {
            assert!(message.contains("No Serious Sam 2 archives"), "{message}");
            assert!(!can_retry);
        }
        other => panic!("{other:?}"),
    }
    assert!(
        !dir.path().join("game-data").exists(),
        "nothing was written"
    );
    // Back returns to the welcome screen.
    tap(&mut flow, "Back");
    assert!(matches!(flow.screen().view(), ImportView::Welcome { .. }));
}

#[test]
fn a_read_error_offers_try_again_which_resumes_with_the_same_folder() {
    let dir = tempfile::tempdir().unwrap();
    let mut source = install();
    source.fail_reading("Patch_02_068.gro", 5);
    let mut flow = flow_with(TestBackend::new(Some(source)), dir.path(), accepting());
    tap(&mut flow, "Choose game folder");
    settle(&mut flow);
    assert!(
        matches!(flow.screen().view(), ImportView::Failed { can_retry: true, message, .. } if message.contains("Patch_02_068.gro")),
        "{:?}",
        flow.screen().view()
    );
    // The big archive before it is already whole.
    assert!(dir.path().join("game-data").join("All_PC_01.gro").is_file());
    tap(&mut flow, "Try again");
    assert!(matches!(flow.screen().view(), ImportView::Reading { .. }));
    settle(&mut flow);
    assert!(matches!(flow.screen().view(), ImportView::Failed { .. }));
}

#[test]
fn a_copy_that_fails_the_install_check_is_refused_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let refuse: Validator = Arc::new(|_| Verdict {
        usable: false,
        headline: "This folder cannot be used: 1 error".into(),
        lines: vec!["ERROR: All_PC_01.gro is damaged".into()],
        damaged: Vec::new(),
    });
    let mut flow = flow_with(TestBackend::new(Some(install())), dir.path(), refuse);
    tap(&mut flow, "Choose game folder");
    assert_eq!(settle(&mut flow), FlowEvent::None);
    match flow.screen().view() {
        ImportView::Failed {
            message, can_retry, ..
        } => {
            assert!(
                message.contains("cannot be used") && message.contains("damaged"),
                "{message}"
            );
            assert!(!can_retry);
        }
        other => panic!("{other:?}"),
    }
}

/// A check that reads the destination's `All_PC_01.gro` for real: damaged unless it holds what the source holds.
fn reading() -> Validator {
    Arc::new(|dir: &Path| {
        let whole = ss2_import::fake::pattern("All_PC_01.gro", 1_500_000);
        let ok = std::fs::read(dir.join("All_PC_01.gro")).is_ok_and(|b| b == whole);
        Verdict {
            usable: ok,
            headline: if ok {
                "Serious Sam 2 found: the install looks complete".into()
            } else {
                "This folder cannot be used: 1 error".into()
            },
            lines: Vec::new(),
            damaged: if ok {
                Vec::new()
            } else {
                vec!["All_PC_01.gro".into()]
            },
        }
    })
}

/// T03-141: a damaged archive of the copy has the size of the source's file, so the copy skipped it for ever: the check's
/// answer removes it and the page offers to try again, which writes it anew.
#[test]
fn a_damaged_archive_of_the_copy_is_copied_again_after_try_again() {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("game-data");
    std::fs::create_dir_all(&copy).unwrap();
    // Right size, wrong content: what a copy cut short by a storage that lost its last blocks can look like.
    std::fs::write(copy.join("All_PC_01.gro"), vec![0u8; 1_500_000]).unwrap();
    let mut flow = flow_with(TestBackend::new(Some(install())), dir.path(), reading());
    tap(&mut flow, "Choose game folder");
    assert_eq!(settle(&mut flow), FlowEvent::None);
    match flow.screen().view() {
        ImportView::Failed {
            message,
            hint,
            can_retry,
        } => {
            assert!(message.contains("cannot be used"), "{message}");
            assert!(*can_retry, "the page offers to try again");
            assert!(hint.contains("All_PC_01.gro"), "{hint}");
        }
        other => panic!("{other:?}"),
    }
    assert!(
        !copy.join("All_PC_01.gro").exists(),
        "the damaged copy is gone"
    );
    assert!(
        copy.join("Patch_02_068.gro").is_file(),
        "what is whole stays"
    );
    tap(&mut flow, "Try again");
    assert_eq!(settle(&mut flow), FlowEvent::Accepted(copy.clone()));
    assert_eq!(
        std::fs::read(copy.join("All_PC_01.gro")).unwrap(),
        ss2_import::fake::pattern("All_PC_01.gro", 1_500_000)
    );
}

/// T03-141: the check of a folder used in place can name damaged files too; the player's own folder is never touched.
#[test]
fn a_damaged_archive_of_a_folder_used_in_place_is_not_removed() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("All_PC_01.gro"), b"x").unwrap();
    let backend = phone(true, false);
    let setup = Setup {
        backend,
        dest: dir.path().join("elsewhere").join("game-data"),
    };
    let damaged: Validator = Arc::new(|_| Verdict {
        usable: false,
        headline: "This folder cannot be used: 1 error".into(),
        lines: Vec::new(),
        damaged: vec!["All_PC_01.gro".into()],
    });
    let mut flow = ImportFlow::new(&setup, None, false, damaged);
    let found = dir.path().to_path_buf();
    flow.set_finder(Arc::new(move || Some(found.clone())));
    tap(&mut flow, "Look for the folder again");
    assert_eq!(settle(&mut flow), FlowEvent::None);
    assert!(
        matches!(
            flow.screen().view(),
            ImportView::Failed {
                can_retry: false,
                ..
            }
        ),
        "{:?}",
        flow.screen().view()
    );
    assert!(dir.path().join("All_PC_01.gro").is_file());
}

/// T03-141: a copy is "not finished" from its first file until it is whole and has passed the check.
#[test]
fn a_copy_is_marked_unfinished_until_it_passed_the_check() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("game-data").join(UNFINISHED_MARKER);
    let refuse: Validator = Arc::new(|_| Verdict {
        usable: false,
        headline: "This folder cannot be used: 1 error".into(),
        lines: Vec::new(),
        damaged: Vec::new(),
    });
    let mut flow = flow_with(TestBackend::new(Some(install())), dir.path(), refuse);
    tap(&mut flow, "Choose game folder");
    settle(&mut flow);
    assert!(marker.is_file(), "a copy the check refused is not finished");
    // The next start of the flow offers to go on, though no piece is left.
    let backend = Arc::new(TestBackend {
        state: Mutex::new(PickState::Idle),
        next: Mutex::new(None),
        remembered: Some(Arc::new(install())),
        picks: Mutex::new(0),
        fail_to_open: false,
    });
    let mut again = flow_with(backend, dir.path(), accepting());
    assert!(matches!(
        again.screen().view(),
        ImportView::Welcome {
            unfinished: true,
            ..
        }
    ));
    tap(&mut again, "Continue copying");
    assert_eq!(
        settle(&mut again),
        FlowEvent::Accepted(dir.path().join("game-data"))
    );
    assert!(!marker.exists(), "whole and checked: the mark is gone");
    assert!(!is_unfinished_copy(
        &dir.path().join("game-data"),
        &dir.path().join("game-data")
    ));
}

/// T03-141: nothing is written into a folder used in place, so it never gets the mark.
#[test]
fn a_folder_used_in_place_never_gets_the_mark() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("SeriousSam2");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("All_PC_01.gro"), b"x").unwrap();
    let setup = Setup {
        backend: phone(true, false),
        dest: dir.path().join("game-data"),
    };
    let mut flow = ImportFlow::new(&setup, None, false, accepting());
    let found = source.clone();
    flow.set_finder(Arc::new(move || Some(found.clone())));
    tap(&mut flow, "Look for the folder again");
    assert_eq!(settle(&mut flow), FlowEvent::Accepted(source.clone()));
    assert!(!source.join(UNFINISHED_MARKER).exists());
    assert!(!dir.path().join("game-data").exists());
}

/// T03-141: the app's own folder, found by the look in the storage, is not played while its copy is unfinished.
#[test]
fn the_apps_own_unfinished_folder_is_not_taken_as_an_install_found_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("game-data");
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::write(copy.join("All_PC_01.gro"), b"x").unwrap();
    std::fs::write(copy.join(UNFINISHED_MARKER), b"m").unwrap();
    let setup = Setup {
        backend: phone(true, false),
        dest: copy.clone(),
    };
    let mut flow = ImportFlow::new(&setup, None, false, accepting());
    let found = copy.clone();
    flow.set_finder(Arc::new(move || Some(found.clone())));
    tap(&mut flow, "Look for the folder again");
    assert_eq!(flow.poll(), FlowEvent::None);
    assert!(matches!(
        flow.screen().view(),
        ImportView::Welcome {
            unfinished: true,
            ..
        }
    ));
    let text: String = flow
        .screen()
        .draw()
        .texts
        .iter()
        .map(|t| t.text.to_string())
        .collect();
    assert!(text.contains("was not finished"), "{text}");
}

/// T03-164: an import into a whole copy that was stopped leaves that copy to be played, at the start and by the look for the
/// folder, and the next import still goes on with it.
#[test]
fn a_whole_copy_is_played_beside_an_import_that_was_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("game-data");
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::write(copy.join("All_PC_01.gro"), b"x").unwrap();
    std::fs::write(copy.join(UPDATE_MARKER), b"m").unwrap();
    std::fs::write(copy.join("Patch_02_070.gro.part"), b"half").unwrap();
    assert!(!is_unfinished_copy(&copy, &copy));
    let setup = Setup {
        backend: phone(true, false),
        dest: copy.clone(),
    };
    let mut flow = ImportFlow::new(&setup, None, false, accepting());
    let found = copy.clone();
    flow.set_finder(Arc::new(move || Some(found.clone())));
    assert!(matches!(
        flow.screen().view(),
        ImportView::Welcome {
            unfinished: true,
            ..
        }
    ));
    tap(&mut flow, "Look for the folder again");
    assert_eq!(settle(&mut flow), FlowEvent::Accepted(copy.clone()));
    assert!(
        copy.join(UPDATE_MARKER).is_file() && !is_unfinished_copy(&copy, &copy),
        "nothing was copied: the next start must not take the piece for a first copy's"
    );
}

/// T03-141: which folder a start must not play from.
#[test]
fn the_start_does_not_play_from_an_unfinished_copy_of_the_app() {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("game-data");
    let other = dir.path().join("SeriousSam2");
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    // An older version's copy (no mark, no piece) and a folder from adb push: complete as before.
    std::fs::write(copy.join("All_PC_01.gro"), b"x").unwrap();
    assert!(!is_unfinished_copy(&copy, &copy));
    std::fs::write(copy.join(UNFINISHED_MARKER), b"m").unwrap();
    assert!(is_unfinished_copy(&copy, &copy));
    assert!(
        is_unfinished_copy(&copy, &copy.join("..").join("game-data")),
        "the same folder by another way"
    );
    // The player plays from a folder of their own: the leftover copy does not matter.
    assert!(!is_unfinished_copy(&copy, &other));
    std::fs::remove_file(copy.join(UNFINISHED_MARKER)).unwrap();
    std::fs::write(copy.join("Patch_02_068.gro.part"), b"p").unwrap();
    assert!(is_unfinished_copy(&copy, &copy), "a piece alone is enough");
}

#[test]
fn leaving_the_picker_returns_to_the_welcome_screen() {
    let dir = tempfile::tempdir().unwrap();
    let mut flow = flow_with(TestBackend::new(None), dir.path(), accepting());
    tap(&mut flow, "Choose game folder");
    assert_eq!(*flow.screen().view(), ImportView::Picking);
    flow.poll();
    assert!(matches!(flow.screen().view(), ImportView::Welcome { .. }));
}

#[test]
fn cancel_while_the_picker_is_open_goes_back_and_a_late_answer_is_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let backend = TestBackend::new(Some(install()));
    let mut flow = flow_with(backend.clone(), dir.path(), accepting());
    tap(&mut flow, "Choose game folder");
    tap(&mut flow, "Cancel");
    assert!(matches!(flow.screen().view(), ImportView::Welcome { .. }));
    // The picker answered after all: nothing starts by itself.
    assert_eq!(flow.poll(), FlowEvent::None);
    assert!(matches!(flow.screen().view(), ImportView::Welcome { .. }));
}

#[test]
fn a_picker_that_cannot_open_is_an_error_message_not_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let backend = Arc::new(TestBackend {
        state: Mutex::new(PickState::Idle),
        next: Mutex::new(None),
        remembered: None,
        picks: Mutex::new(0),
        fail_to_open: true,
    });
    let mut flow = flow_with(backend, dir.path(), accepting());
    tap(&mut flow, "Choose game folder");
    match flow.screen().view() {
        ImportView::Failed { message, .. } => assert!(message.contains("no activity"), "{message}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_remembered_folder_is_offered_and_used() {
    let dir = tempfile::tempdir().unwrap();
    let backend = Arc::new(TestBackend {
        state: Mutex::new(PickState::Idle),
        next: Mutex::new(None),
        remembered: Some(Arc::new(install())),
        picks: Mutex::new(0),
        fail_to_open: false,
    });
    let mut flow = flow_with(backend.clone(), dir.path(), accepting());
    assert!(matches!(
        flow.screen().view(),
        ImportView::Welcome { remembered: Some(name), unfinished: false } if name == "Serious Sam 2"
    ));
    tap(&mut flow, "Import again");
    assert_eq!(*backend.picks.lock().unwrap(), 0, "the picker did not open");
    assert!(matches!(settle(&mut flow), FlowEvent::Accepted(_)));
}

#[test]
fn after_a_copy_was_cut_off_the_page_offers_to_go_on() {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("game-data");
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::write(copy.join("All_PC_01.gro.part"), b"a piece").unwrap();
    let backend = Arc::new(TestBackend {
        state: Mutex::new(PickState::Idle),
        next: Mutex::new(None),
        remembered: Some(Arc::new(install())),
        picks: Mutex::new(0),
        fail_to_open: false,
    });
    let mut flow = flow_with(backend, dir.path(), accepting());
    tap(&mut flow, "Continue copying");
    assert!(matches!(settle(&mut flow), FlowEvent::Accepted(_)));
    assert!(!copy.join("All_PC_01.gro.part").exists());
}

#[test]
fn type_a_path_and_quit_are_events_for_the_scene() {
    let dir = tempfile::tempdir().unwrap();
    let mut flow = flow_with(TestBackend::new(None), dir.path(), accepting());
    assert_eq!(tap(&mut flow, "Type a path"), FlowEvent::TypePath);
    assert_eq!(tap(&mut flow, "Quit"), FlowEvent::Quit);
}

#[test]
fn the_left_behind_sentence_names_and_counts() {
    let plan = Plan {
        root_name: "x".into(),
        skipped: (0..8)
            .map(|i| ss2_import::plan::Skipped {
                name: format!("n{i}"),
                is_dir: true,
                reason: "r",
            })
            .collect(),
        ..Plan::default()
    };
    let text = left_behind(&plan).unwrap();
    assert!(
        text.contains("n0 (r)") && text.contains("n5 (r)") && text.contains("2 more"),
        "{text}"
    );
    assert!(!text.contains("n6"));
    let with_mods = Plan {
        mods_left: (0..4)
            .map(|i| ss2_import::plan::LeftMod {
                id: format!("m{i}"),
                reason: ss2_import::plan::LeftReason::NoArchive,
            })
            .collect(),
        skipped: Vec::new(),
        ..Plan::default()
    };
    assert_eq!(
        left_behind(&with_mods).unwrap(),
        "Not copied, because the engine does not read them: m0 (a mod without an archive), m1 (a mod without an archive), m2 (a mod without an archive), m3 (a mod without an archive)."
    );
    // The mods come first, and the count covers both.
    let both = Plan {
        skipped: plan.skipped.clone(),
        ..with_mods
    };
    let text = left_behind(&both).unwrap();
    assert!(
        text.contains("m3 (a mod without an archive), n0 (r), n1 (r)") && text.contains("6 more"),
        "{text}"
    );
    assert_eq!(
        left_behind(&Plan {
            skipped: Vec::new(),
            ..plan
        }),
        None
    );
}

// ---------------------------------------------------------------------------------------------------------------------------------
// In the scene

mod scene {
    use super::*;
    use crate::data_location::Answer;
    use crate::play::Levels;
    use crate::wizard_scene::{Answerer, Opener, Outcome, WizardScene};
    use ss2_ui::data_wizard::{DataWizard, WizardCommand, WizardInput};

    fn scene(
        backend: Arc<TestBackend>,
        dir: &Path,
        opened: Arc<Mutex<Vec<PathBuf>>>,
        commands: Arc<Mutex<Vec<WizardCommand>>>,
    ) -> WizardScene {
        let answerer: Answerer = Arc::new(move |command: WizardCommand| {
            commands.lock().unwrap().push(command.clone());
            match command {
                WizardCommand::Accept(dir) => Answer::Chosen {
                    dir,
                    save_error: None,
                },
                WizardCommand::Quit => Answer::Quit,
                _ => Answer::Candidates(Vec::new()),
            }
        });
        let opener: Opener = Arc::new(move |dir: &Path| {
            opened.lock().unwrap().push(dir.to_path_buf());
            Levels::new(None)
        });
        let setup = Setup {
            backend,
            dest: dir.join("game-data"),
        };
        let flow = ImportFlow::new(&setup, None, true, accepting());
        WizardScene::with_import(DataWizard::new(None), answerer, opener, flow)
    }

    fn press(scene: &mut WizardScene, at: Vec2) {
        scene.handle(WizardInput::Ui(UiInput::PointerPressed(at)));
        scene.handle(WizardInput::Ui(UiInput::PointerReleased(at)));
    }

    #[test]
    fn a_tap_imports_remembers_and_opens_the_copy() {
        let dir = tempfile::tempdir().unwrap();
        let opened = Arc::new(Mutex::new(Vec::new()));
        let commands = Arc::new(Mutex::new(Vec::new()));
        let mut scene = scene(
            TestBackend::new(Some(install())),
            dir.path(),
            opened.clone(),
            commands.clone(),
        );
        assert!(scene.importing());
        assert!(
            commands.lock().unwrap().is_empty(),
            "the typed-path wizard does not search on its own"
        );
        // The first button of the welcome screen.
        let pick = ImportScreen::new(None, true).buttons()[0].1;
        press(&mut scene, center(pick));
        let until = Instant::now() + Duration::from_secs(30);
        let outcome = loop {
            match scene.poll() {
                Outcome::Continue => {}
                other => break other,
            }
            assert!(Instant::now() < until, "never opened");
            std::thread::sleep(Duration::from_millis(2));
        };
        assert!(matches!(outcome, Outcome::Ready(_)));
        assert_eq!(*opened.lock().unwrap(), [dir.path().join("game-data")]);
        assert_eq!(
            *commands.lock().unwrap(),
            [WizardCommand::Accept(dir.path().join("game-data"))]
        );
    }

    #[test]
    fn type_a_path_hands_over_to_the_wizard_and_starts_its_search() {
        let dir = tempfile::tempdir().unwrap();
        let commands = Arc::new(Mutex::new(Vec::new()));
        let mut scene = scene(
            TestBackend::new(None),
            dir.path(),
            Arc::default(),
            commands.clone(),
        );
        let type_path = ImportScreen::new(None, true).buttons()[1].1;
        press(&mut scene, center(type_path));
        assert!(!scene.importing());
        let until = Instant::now() + Duration::from_secs(10);
        while commands.lock().unwrap().is_empty() {
            scene.poll();
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(commands.lock().unwrap()[0], WizardCommand::Search);
    }

    #[test]
    fn quit_and_the_keyboard() {
        let dir = tempfile::tempdir().unwrap();
        let mut scene = scene(
            TestBackend::new(None),
            dir.path(),
            Arc::default(),
            Arc::default(),
        );
        // Typing does nothing on the import screens, and they are not "typing" for the key mapping.
        scene.handle(WizardInput::Text("abc".into()));
        assert!(!scene.typing());
        let quit = ImportScreen::new(None, true).buttons()[2].1;
        press(&mut scene, center(quit));
        assert!(matches!(scene.poll(), Outcome::Quit));
    }
}

use ss2_ui::import_screen::ImportScreen;
use std::path::PathBuf;

/// The import screens as the window draws them, rendered offscreen. With `SS2_IMPORT_SHOT` set to a folder the images are
/// saved there to be looked at.
#[test]
fn the_import_screens_render_offscreen() {
    use ss2_render::{RenderError, Renderer};
    let _gpu = crate::test_frames::gpu_guard();
    let mut renderer = match Renderer::new_offscreen((1280, 720)) {
        Ok(r) => r,
        Err(RenderError::NoAdapter(reason)) => {
            eprintln!("SKIPPED (no GPU adapter): {reason}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let mut screen = ImportScreen::new(
        Some("Choose the folder where Serious Sam 2 is installed".into()),
        false,
    );
    let views = [
        ("import-welcome", ImportView::Welcome { remembered: None, unfinished: false }),
        ("import-picking", ImportView::Picking),
        (
            "import-copying",
            ImportView::Copying(CopyView {
                folder: "Serious Sam 2".into(),
                fraction: 0.37,
                headline: "Copying file 3 of 8".into(),
                detail: "1.1 GB of 3 GB (2 already there from before)".into(),
                pace: "45 MB a second, about a minute left".into(),
                current: "All_PC_02.gro".into(),
                note: Some("Not copied, because the engine does not read them: Bin (the original's Windows programs), Content (the editor files, loose levels and profiles), Sam2.log (a log of the PC game).".into()),
                patch: vec![
                    "The folder is at patch level 2.100 (build 800000).".into(),
                    "Your copy is at patch level 2.068.".into(),
                    "Files of your old copy that this folder does not have are removed at the end.".into(),
                ],
            }),
        ),
        (
            "import-failed",
            ImportView::Failed {
                message: "Reading Movies_PC_01.gro failed: the card was removed.".into(),
                hint: "Check that the folder and its storage are still there, then try again: files that are already copied are kept.".into(),
                can_retry: true,
            },
        ),
    ];
    let bg: Vec<u8> = ss2_ui::theme::BACKGROUND
        .0
        .iter()
        .map(|c| (c * 255.0).round() as u8)
        .collect();
    for (name, view) in views {
        screen.show(view);
        let list = screen.draw();
        let image = renderer
            .render_to_image(&list, ss2_ui::theme::BACKGROUND)
            .unwrap();
        let drawn = image
            .pixels
            .chunks(4)
            .filter(|p| p.iter().zip(&bg).any(|(a, b)| a.abs_diff(*b) > 8))
            .count();
        assert!(
            drawn > 1280 * 720 / 50,
            "{name}: something is drawn ({drawn} pixels)"
        );
        if let Some(dir) = std::env::var_os("SS2_IMPORT_SHOT") {
            crate::screenshot::save_png(&Path::new(&dir).join(format!("{name}.png")), &image)
                .unwrap();
        }
    }
    // A phone after a copy that was cut off, with the longest text.
    screen.set_access(AccessState::Needed);
    screen.show(ImportView::Welcome {
        remembered: Some("Serious Sam 2".into()),
        unfinished: true,
    });
    let image = renderer
        .render_to_image(&screen.draw(), ss2_ui::theme::BACKGROUND)
        .unwrap();
    if let Some(dir) = std::env::var_os("SS2_IMPORT_SHOT") {
        crate::screenshot::save_png(&Path::new(&dir).join("import-unfinished.png"), &image)
            .unwrap();
    }
    // A phone's first screen (T03-080), before and after the permission.
    let mut flow = phone_flow(phone(false, false), None);
    for name in ["import-phone", "import-phone-not-found"] {
        let image = renderer
            .render_to_image(&flow.screen().draw(), ss2_ui::theme::BACKGROUND)
            .unwrap();
        if let Some(dir) = std::env::var_os("SS2_IMPORT_SHOT") {
            crate::screenshot::save_png(&Path::new(&dir).join(format!("{name}.png")), &image)
                .unwrap();
        }
        flow = phone_flow(phone(true, false), None);
        tap(&mut flow, "Look for the folder again");
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------
// All files access on a phone (T03-080)

/// A phone: the permission is `access`, asking opens "settings" (counted), the picker is the plain test one.
struct PhoneBackend {
    inner: Arc<TestBackend>,
    access: Mutex<bool>,
    asked: Mutex<u32>,
    settings_fail: bool,
}

impl Backend for PhoneBackend {
    fn start_pick(&self) -> Result<(), String> {
        self.inner.start_pick()
    }
    fn poll_pick(&self) -> PickState {
        self.inner.poll_pick()
    }
    fn remembered(&self) -> Option<Arc<dyn SourceTree>> {
        None
    }
    fn free_space(&self, _dir: &Path) -> Option<u64> {
        None
    }
    fn all_files_access(&self) -> Option<bool> {
        Some(*self.access.lock().unwrap())
    }
    fn request_all_files_access(&self) -> Result<(), String> {
        *self.asked.lock().unwrap() += 1;
        if self.settings_fail {
            Err("no settings".into())
        } else {
            Ok(())
        }
    }
}

fn phone(access: bool, settings_fail: bool) -> Arc<PhoneBackend> {
    Arc::new(PhoneBackend {
        inner: TestBackend::new(None),
        access: Mutex::new(access),
        asked: Mutex::new(0),
        settings_fail,
    })
}

fn phone_flow(backend: Arc<PhoneBackend>, found: Option<PathBuf>) -> ImportFlow {
    let setup = Setup {
        backend,
        dest: PathBuf::from("unused-game-data"),
    };
    let mut flow = ImportFlow::new(&setup, None, false, accepting());
    flow.set_finder(Arc::new(move || found.clone()));
    flow
}

#[test]
fn without_the_permission_the_first_button_asks_for_it_and_nothing_is_read() {
    let backend = phone(false, false);
    let mut flow = phone_flow(backend.clone(), None);
    assert_eq!(flow.screen().access(), AccessState::Needed);
    assert_eq!(flow.screen().buttons()[0].0, "Allow access to all files");
    assert_eq!(tap(&mut flow, "Allow access to all files"), FlowEvent::None);
    assert_eq!(*backend.asked.lock().unwrap(), 1);
    assert!(matches!(flow.screen().view(), ImportView::Welcome { .. }));
}

#[test]
fn coming_back_with_the_permission_finds_the_folder_checks_it_in_place_and_accepts_it() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("All_PC_01.gro"), b"x").unwrap();
    let backend = phone(false, false);
    let mut flow = phone_flow(backend.clone(), Some(dir.path().to_path_buf()));
    tap(&mut flow, "Allow access to all files");
    *backend.access.lock().unwrap() = true;
    let until = Instant::now() + Duration::from_secs(10);
    let accepted = loop {
        match flow.poll() {
            FlowEvent::None => {}
            other => break other,
        }
        assert!(
            Instant::now() < until,
            "stuck on {:?}",
            flow.screen().view()
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    // Nothing was copied: the folder found is the one accepted.
    assert_eq!(accepted, FlowEvent::Accepted(dir.path().to_path_buf()));
}

#[test]
fn with_the_permission_and_no_folder_the_screen_says_what_to_copy() {
    let backend = phone(true, false);
    let mut flow = phone_flow(backend, None);
    assert_eq!(flow.screen().access(), AccessState::Granted);
    assert_eq!(tap(&mut flow, "Look for the folder again"), FlowEvent::None);
    assert!(matches!(flow.screen().view(), ImportView::Welcome { .. }));
    let text: String = flow
        .screen()
        .draw()
        .texts
        .iter()
        .map(|t| t.text.to_string())
        .collect();
    assert!(text.contains("SeriousSam2"), "{text}");
    assert!(text.contains("was not found on this phone"), "{text}");
    assert!(!text.contains("Allow access"), "it is allowed: {text}");
}

#[test]
fn a_settings_page_that_does_not_open_is_a_sentence_not_an_error_screen() {
    let backend = phone(false, true);
    let mut flow = phone_flow(backend, None);
    tap(&mut flow, "Allow access to all files");
    assert!(matches!(flow.screen().view(), ImportView::Welcome { .. }));
    let text: String = flow
        .screen()
        .draw()
        .texts
        .iter()
        .map(|t| t.text.to_string())
        .collect();
    assert!(text.contains("did not open"), "{text}");
}

/// T03-141: a copy goes into the app's own folder, which needs no permission: a copy that fails the check shows why, also
/// on a phone whose player never allowed all files access.
#[test]
fn a_copy_that_fails_the_check_on_a_phone_without_the_permission_shows_the_failure() {
    let dir = tempfile::tempdir().unwrap();
    let backend = Arc::new(PhoneBackend {
        inner: TestBackend::new(Some(install())),
        access: Mutex::new(false),
        asked: Mutex::new(0),
        settings_fail: false,
    });
    let setup = Setup {
        backend,
        dest: dir.path().join("game-data"),
    };
    let refuse: Validator = Arc::new(|_| Verdict {
        usable: false,
        headline: "This folder cannot be used: 1 error".into(),
        lines: vec!["ERROR: All_PC_02.gro is missing".into()],
        damaged: Vec::new(),
    });
    let mut flow = ImportFlow::new(&setup, None, false, refuse);
    flow.set_finder(Arc::new(|| None));
    tap(&mut flow, "Choose game folder");
    assert_eq!(settle(&mut flow), FlowEvent::None);
    match flow.screen().view() {
        ImportView::Failed { message, .. } => {
            assert!(message.contains("All_PC_02.gro is missing"), "{message}")
        }
        other => panic!("the failure must show, not {other:?}"),
    }
}

#[test]
fn a_permission_taken_away_during_the_check_goes_back_to_the_permission_screen() {
    let dir = tempfile::tempdir().unwrap();
    // The folder is unreadable (no archive): the check fails, but the permission is what is missing.
    let backend = phone(true, false);
    let mut flow = phone_flow(backend.clone(), Some(dir.path().to_path_buf()));
    tap(&mut flow, "Look for the folder again");
    *backend.access.lock().unwrap() = false;
    let until = Instant::now() + Duration::from_secs(10);
    while !matches!(flow.screen().view(), ImportView::Welcome { .. })
        || matches!(flow.screen().view(), ImportView::Verifying)
    {
        flow.poll();
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!matches!(flow.screen().view(), ImportView::Failed { .. }));
}

/// T10-195: every sentence the import says that is not on the screen's own page is a sentence of the catalog of ours (`SS2RSImport.*`), so a Russian or a German
/// phone reads it in its language: the error texts and their hints, the reasons for leaving a file behind, and the literals of the flow.
mod said_in_the_language {
    use ss2_import::ImportError;
    use ss2_ui::l10n::own_table;
    use ss2_ui::own_text::{is_known, say};

    fn every_error() -> Vec<ImportError> {
        vec![
            ImportError::Unreadable {
                what: "Download".into(),
                reason: "no such folder".into(),
            },
            ImportError::NoArchives,
            ImportError::PackedCopy {
                name: "SeriousSam2.zip".into(),
            },
            ImportError::NotThisGame { archives: 3 },
            ImportError::NotEnoughSpace {
                needed: 5 << 30,
                free: 1 << 30,
            },
            ImportError::Source {
                file: "All_PC_01.gro".into(),
                reason: "i/o error".into(),
            },
            ImportError::Dest {
                file: "All_PC_01.gro".into(),
                reason: "i/o error".into(),
                storage_full: false,
            },
            ImportError::Dest {
                file: "All_PC_01.gro".into(),
                reason: "no space".into(),
                storage_full: true,
            },
            ImportError::SizeMismatch {
                file: "All_PC_01.gro".into(),
                expected: 100,
                got: 90,
            },
            ImportError::UnsafeName("..".into()),
            ImportError::Cancelled,
            ImportError::Worker("no thread".into()),
        ]
    }

    #[test]
    fn every_error_and_its_hint_has_a_line_in_each_language() {
        for error in every_error() {
            for text in [error.message(), error.hint().to_owned()] {
                assert!(is_known(&text), "no template for: {text}");
                for folder in ["deu", "rus"] {
                    let said = say(&own_table(folder), &text);
                    assert_ne!(said, text, "{folder}: {text}");
                    assert!(!said.contains('{'), "{folder}: a hole is left in {said}");
                }
            }
        }
    }

    /// The file names and reasons of the system stay as they are inside the sentence.
    #[test]
    fn the_names_in_a_sentence_stay() {
        let error = ImportError::PackedCopy {
            name: "SeriousSam2.zip".into(),
        };
        for folder in ["deu", "rus"] {
            let message = error.message();
            let said = say(&own_table(folder), &message);
            assert!(said.contains("SeriousSam2.zip"), "{said}");
        }
    }

    /// The reasons a file is left behind are read from the source of the plan, so a new one without a line fails here.
    #[test]
    fn every_reason_for_leaving_a_file_behind_has_a_line() {
        let source = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ss2-import/src/plan.rs"),
        )
        .unwrap()
        .replace("\r\n", "\n");
        let start = source.find("fn skip_reason").unwrap();
        let body = &source[start..source[start..].find("\n}\n").unwrap() + start];
        let reasons: Vec<&str> = body
            .split("=> \"")
            .skip(1)
            .filter_map(|part| part.split('"').next())
            .collect();
        assert!(reasons.len() >= 7, "{reasons:?}");
        for reason in reasons {
            assert!(is_known(reason), "no template for: {reason}");
            for folder in ["deu", "rus"] {
                let said = say(&own_table(folder), reason);
                assert_ne!(said, reason, "{folder}: {reason}");
            }
        }
    }

    /// T03-061: every reason a mod is left behind has a line in each language.
    #[test]
    fn every_reason_for_leaving_a_mod_behind_has_a_line() {
        for reason in ss2_import::plan::LeftReason::all() {
            let text = reason.text();
            assert!(is_known(text), "no template for: {text}");
            for folder in ["deu", "rus"] {
                assert_ne!(say(&own_table(folder), text), text, "{folder}: {text}");
            }
        }
        // And inside the sentence of the note, with the name of the mod kept.
        let note = "Not copied, because the engine does not read them: Native (a mod that needs program code this game cannot run), Bin (the original's Windows programs).";
        let said = say(&own_table("deu"), note);
        assert!(
            said.contains("Native (") && !said.contains("a mod that"),
            "{said}"
        );
    }

    /// The sentences written in `import_flow.rs` itself: every literal of a sentence, with its holes filled with something, is in the catalog.
    #[test]
    fn every_sentence_of_the_flow_has_a_line_in_each_language() {
        let source = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/import_flow.rs"),
        )
        .unwrap()
        .replace("\r\n", "\n");
        let cut = source.find("\n#[cfg(test)]").unwrap_or(source.len());
        let mut checked = 0;
        for line in source[..cut].lines() {
            let line = line.trim();
            if line.starts_with("//") || line.contains("tracing::") {
                continue;
            }
            for literal in line.split('"').skip(1).step_by(2) {
                let starts_a_sentence = literal.starts_with(|c: char| c.is_ascii_uppercase());
                if !starts_a_sentence || !literal.contains(' ') || literal.len() < 12 {
                    continue;
                }
                // The holes of a `format!`: `{}`, `{shown}`, `{reason}` are filled with a number, which is what a hole of a count needs.
                let mut text = String::new();
                let mut rest = literal;
                while let Some(open) = rest.find('{') {
                    text.push_str(&rest[..open]);
                    let close = rest[open..].find('}').map_or(rest.len(), |c| open + c + 1);
                    text.push('1');
                    rest = &rest[close..];
                }
                text.push_str(rest);
                assert!(is_known(&text), "no template for: {literal}");
                for folder in ["deu", "rus"] {
                    assert_ne!(say(&own_table(folder), &text), text, "{folder}: {literal}");
                }
                checked += 1;
            }
        }
        assert!(checked >= 10, "{checked}");
    }

    /// T10-195: a label in German or Russian is not wider than its button (as the font draws it, with a margin of 20 units each side).
    #[test]
    fn every_translated_button_label_fits_its_button() {
        use ss2_ui::import_screen::{AccessState, CopyView, ImportScreen, ImportView};
        let views = [
            ImportView::Welcome {
                remembered: Some("Serious Sam 2".into()),
                unfinished: true,
            },
            ImportView::Welcome {
                remembered: None,
                unfinished: false,
            },
            ImportView::Picking,
            ImportView::Copying(CopyView::default()),
            ImportView::Failed {
                message: "m".into(),
                hint: "h".into(),
                can_retry: true,
            },
            ImportView::Failed {
                message: "m".into(),
                hint: "h".into(),
                can_retry: false,
            },
            ImportView::Done,
        ];
        let (mut too_wide, mut checked) = (Vec::new(), 0);
        for folder in ["deu", "rus"] {
            for access in [AccessState::Needed, AccessState::Granted] {
                for view in &views {
                    for quit in ["Quit", "Back to Menu"] {
                        let mut s = ImportScreen::new(None, true);
                        s.set_strings(own_table(folder));
                        s.set_access(access);
                        s.set_quit_label(quit);
                        s.show(view.clone());
                        let list = s.draw();
                        for (label, rect) in s.buttons() {
                            let said = s.say(label);
                            let Some(run) = list.texts.iter().find(|t| t.text == said) else {
                                continue;
                            };
                            let room = rect.w - 40.0;
                            checked += 1;
                            if ss2_render::text_width(&said, run.size) > room {
                                too_wide.push(format!("{folder}: {said} ({label})"));
                            }
                        }
                    }
                }
            }
        }
        too_wide.sort();
        too_wide.dedup();
        assert!(checked > 50, "{checked}");
        assert!(too_wide.is_empty(), "{}", too_wide.join("\n"));
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------
// A re-import over an older copy (T03-150)

mod over_an_older_copy {
    use super::*;
    use ss2_import::plan::plan;

    /// The first edition: an older patch and a mod the second does not have.
    fn first_edition() -> FakeSource {
        let mut s = FakeSource::new("Serious Sam 2");
        s.file("All_PC_01.gro", 1_500_000);
        s.file("Patch_02_067.gro", 20);
        s.file("Content/Gone/Gone.gro", 5);
        s.file("Content/Mod/x.gro", 5);
        s
    }

    const OLD_PATCH: &str = "Patch_02_067.gro";
    const GONE: &str = "Content/Gone/Gone.gro";
    /// What the player's own files look like next to the copy; never the import's.
    const THEIRS: [&str; 3] = ["Sam2.log", "saves/slot1.sav", "Content/CurrentMod.txt"];

    /// A folder `game-data` that holds the first edition, whole and checked, with the player's own files beside it.
    fn first_copy(dir: &Path) -> PathBuf {
        let mut flow = flow_with(TestBackend::new(Some(first_edition())), dir, accepting());
        tap(&mut flow, "Choose game folder");
        assert_eq!(
            settle(&mut flow),
            FlowEvent::Accepted(dir.join("game-data"))
        );
        let out = dir.join("game-data");
        for name in THEIRS {
            let path = out.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"theirs").unwrap();
        }
        assert!(out.join(OLD_PATCH).is_file() && out.join(GONE).is_file());
        out
    }

    fn drawn(flow: &ImportFlow) -> String {
        flow.screen()
            .draw()
            .texts
            .iter()
            .map(|t| t.text.to_string())
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn assert_theirs_stay(out: &Path) {
        for name in THEIRS {
            assert!(out.join(name).is_file(), "{name} is the player's own");
        }
    }

    /// The test that fails without the fix: the second edition's import leaves the first one's patch and mod in the copy.
    #[test]
    fn a_checked_re_import_leaves_the_copy_with_what_the_new_source_holds() {
        let dir = tempfile::tempdir().unwrap();
        let out = first_copy(dir.path());
        let mut flow = flow_with(TestBackend::new(Some(install())), dir.path(), accepting());
        tap(&mut flow, "Choose game folder");
        assert_eq!(settle(&mut flow), FlowEvent::Accepted(out.clone()));
        assert!(out.join("Patch_02_068.gro").is_file());
        assert!(out.join("Content/Mod/x.gro").is_file());
        assert!(!out.join(OLD_PATCH).exists(), "the old patch is gone");
        assert!(!out.join(GONE).exists() && !out.join("Content/Gone").exists());
        assert_theirs_stay(&out);
        assert!(!out.join(UNFINISHED_MARKER).exists());
    }

    /// The welcome page names the patch level of the copy the app has, before the player copies again; none when there is no copy.
    #[test]
    fn the_welcome_page_names_the_patch_level_of_the_present_copy() {
        let dir = tempfile::tempdir().unwrap();
        let flow = flow_with(TestBackend::new(None), dir.path(), accepting());
        assert!(!drawn(&flow).contains("patch level"), "{}", drawn(&flow));
        first_copy(dir.path());
        let flow = flow_with(TestBackend::new(None), dir.path(), accepting());
        assert!(
            drawn(&flow).contains("Your copy is at patch level 2.067."),
            "{}",
            drawn(&flow)
        );
        // A copy with no patch says that; a copy that was cut off says nothing.
        std::fs::remove_file(dir.path().join("game-data").join(OLD_PATCH)).unwrap();
        let flow = flow_with(TestBackend::new(None), dir.path(), accepting());
        assert!(drawn(&flow).contains("Your copy has no patch."));
        std::fs::write(dir.path().join("game-data").join(UNFINISHED_MARKER), b"x").unwrap();
        let flow = flow_with(TestBackend::new(None), dir.path(), accepting());
        assert!(!drawn(&flow).contains("Your copy"), "{}", drawn(&flow));
    }

    /// The progress page's lines: the folder's patch level, the copy's, and that old files will go, only when they will.
    #[test]
    fn the_progress_page_names_both_patch_levels_and_that_old_files_go() {
        let dir = tempfile::tempdir().unwrap();
        let out = first_copy(dir.path());
        let new_plan = plan(&install()).unwrap();
        let older = ss2_import::patch::present_copy(&out);
        let lines = patch_lines(&new_plan, older.as_ref(), &out, true);
        assert_eq!(
            lines,
            [
                "The folder is at patch level 2.068.",
                "Your copy is at patch level 2.067.",
                "Files of your old copy that this folder does not have are removed at the end."
            ]
        );
        // Nothing is promised when an earlier try was cut off, and no copy means no second line.
        assert_eq!(patch_lines(&new_plan, older.as_ref(), &out, false).len(), 2);
        let none = tempfile::tempdir().unwrap();
        assert_eq!(patch_lines(&new_plan, None, none.path(), true).len(), 1);
        let mut bare = FakeSource::new("x");
        bare.file("All_PC_01.gro", 5);
        assert_eq!(
            patch_lines(&plan(&bare).unwrap(), None, none.path(), true),
            ["The folder has no patch."]
        );
        // The lines are said in German and Russian and fit the canvas.
        for folder in ["deu", "rus"] {
            let mut screen = ImportScreen::new(None, false);
            screen.set_strings(ss2_ui::l10n::own_table(folder));
            screen.show(ImportView::Copying(CopyView {
                folder: "Serious Sam 2".into(),
                patch: lines.clone(),
                ..CopyView::default()
            }));
            let list = screen.draw();
            for line in &lines {
                let said = screen.say(line);
                assert_ne!(&said, line, "{folder}");
                let run = list.texts.iter().find(|t| t.text == said).unwrap();
                assert!(
                    run.pos.y > 190.0 && run.pos.y + run.size < 318.0,
                    "{folder}: {said}"
                );
                assert!(
                    ss2_render::text_width(&said, run.size) < ss2_ui::geometry::CANVAS_W - 120.0,
                    "{folder}: {said}"
                );
            }
        }
    }

    #[test]
    fn a_check_that_refuses_the_copy_takes_nothing_away() {
        let dir = tempfile::tempdir().unwrap();
        let out = first_copy(dir.path());
        let refuse: Validator = Arc::new(|_| Verdict {
            usable: false,
            headline: "This folder cannot be used: 1 error".into(),
            lines: Vec::new(),
            damaged: Vec::new(),
        });
        let mut flow = flow_with(TestBackend::new(Some(install())), dir.path(), refuse);
        tap(&mut flow, "Choose game folder");
        settle(&mut flow);
        assert!(matches!(flow.screen().view(), ImportView::Failed { .. }));
        assert!(out.join(OLD_PATCH).is_file() && out.join(GONE).is_file());
        assert_theirs_stay(&out);
    }

    #[test]
    fn a_copy_that_failed_takes_nothing_away() {
        let dir = tempfile::tempdir().unwrap();
        let out = first_copy(dir.path());
        let mut source = install();
        source.fail_opening("Patch_02_068.gro");
        let mut flow = flow_with(TestBackend::new(Some(source)), dir.path(), accepting());
        tap(&mut flow, "Choose game folder");
        settle(&mut flow);
        assert!(matches!(flow.screen().view(), ImportView::Failed { .. }));
        assert!(out.join(OLD_PATCH).is_file() && out.join(GONE).is_file());
        assert_theirs_stay(&out);
    }

    /// A copy that goes on from one that was cut off is not taken for a whole new one: the next whole import takes the old files away.
    #[test]
    fn a_copy_that_went_on_from_an_unfinished_one_takes_nothing_away_until_the_next_whole_one() {
        let dir = tempfile::tempdir().unwrap();
        let out = first_copy(dir.path());
        std::fs::write(out.join(UNFINISHED_MARKER), b"x").unwrap();
        let mut flow = flow_with(TestBackend::new(Some(install())), dir.path(), accepting());
        tap(&mut flow, "Choose game folder");
        assert_eq!(settle(&mut flow), FlowEvent::Accepted(out.clone()));
        assert!(
            !out.join(UNFINISHED_MARKER).exists(),
            "it is whole and checked"
        );
        assert!(out.join(OLD_PATCH).is_file() && out.join(GONE).is_file());
        let mut again = flow_with(TestBackend::new(Some(install())), dir.path(), accepting());
        tap(&mut again, "Choose game folder");
        assert_eq!(settle(&mut again), FlowEvent::Accepted(out.clone()));
        assert!(!out.join(OLD_PATCH).exists() && !out.join(GONE).exists());
        assert_theirs_stay(&out);
    }

    /// The player's own folder, used where it is, is never a copy to clean up: nothing of the app's copy is touched either.
    #[test]
    fn a_folder_used_in_place_takes_nothing_away() {
        let dir = tempfile::tempdir().unwrap();
        let out = first_copy(dir.path());
        let own = dir.path().join("SeriousSam2");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("All_PC_01.gro"), b"x").unwrap();
        std::fs::write(own.join("Old.gro"), b"x").unwrap();
        let setup = Setup {
            backend: phone(true, false),
            dest: out.clone(),
        };
        let mut flow = ImportFlow::new(&setup, None, false, accepting());
        let found = own.clone();
        flow.set_finder(Arc::new(move || Some(found.clone())));
        tap(&mut flow, "Look for the folder again");
        assert_eq!(settle(&mut flow), FlowEvent::Accepted(own.clone()));
        assert!(own.join("Old.gro").is_file() && own.join("All_PC_01.gro").is_file());
        assert!(out.join(OLD_PATCH).is_file() && out.join(GONE).is_file());
    }

    /// A copy that takes a mod away loses nothing of the mods the new source has but did not copy, and the page that ends it names the ones that were not copied.
    #[test]
    fn the_page_that_ends_the_copy_names_the_mods_that_were_not_copied_and_waits() {
        let dir = tempfile::tempdir().unwrap();
        let mut source = install();
        source.text_file("Content/Native.mod", "MODULES = NativeGame ;");
        source.file("Content/Native/Native.gro", 60_000);
        let mut flow = flow_with(TestBackend::new(Some(source)), dir.path(), accepting());
        tap(&mut flow, "Choose game folder");
        assert_eq!(settle(&mut flow), FlowEvent::None);
        assert_eq!(*flow.screen().view(), ImportView::Done);
        let shown = drawn(&flow);
        assert!(
            shown.contains(
                "These mods were not copied: Native (a mod that needs program code this game cannot run)."
            ),
            "{shown}"
        );
        // It does not go on by itself.
        for _ in 0..5 {
            assert_eq!(flow.poll(), FlowEvent::None);
        }
        assert_eq!(
            tap(&mut flow, "Go on"),
            FlowEvent::Accepted(dir.path().join("game-data"))
        );
        // A second tap does not open it twice.
        assert_eq!(tap_if_any(&mut flow), FlowEvent::None);
    }

    fn tap_if_any(flow: &mut ImportFlow) -> FlowEvent {
        match flow.screen().buttons().first() {
            Some((label, _)) => tap(flow, label),
            None => FlowEvent::None,
        }
    }

    /// The page in German and Russian: the headline, the names kept, the reasons said, and everything on the canvas and above the button.
    #[test]
    fn the_page_that_names_the_mods_reads_in_german_and_russian() {
        let left: Vec<LeftMod> = (0..7)
            .map(|i| LeftMod {
                id: format!("InSamnity{i}"),
                reason: ss2_import::plan::LeftReason::NativeCode(Vec::new()),
            })
            .collect();
        let note = mods_not_copied(&left).unwrap();
        assert!(
            note.contains(
                "InSamnity4 (a mod that needs program code this game cannot run), 2 more."
            )
        );
        assert_eq!(mods_not_copied(&[]), None);
        for (folder, headline) in [
            ("deu", "Gespeichert, aber nicht jeder Mod"),
            ("rus", "Сохранено, но не все моды"),
        ] {
            let mut screen = ImportScreen::new(None, false);
            screen.set_strings(ss2_ui::l10n::own_table(folder));
            screen.set_done_note(Some(note.clone()));
            screen.show(ImportView::Done);
            let list = screen.draw();
            let all: String = list.texts.iter().map(|t| format!("{} ", t.text)).collect();
            assert!(all.contains(headline), "{folder}: {all}");
            assert!(all.contains("InSamnity4 ("), "{folder}: {all}");
            assert!(!all.contains("a mod that needs"), "{folder}: {all}");
            assert!(
                !all.contains("Mods were not") && !all.contains("These mods"),
                "{folder}: {all}"
            );
            let button_y = screen.buttons()[0].1.y;
            for run in list.texts.iter().filter(|t| t.size < 46.0) {
                assert!(run.pos.y + run.size < button_y, "{folder}: {}", run.text);
                assert!(
                    !run.text.ends_with(" ..."),
                    "{folder}: cut off: {}",
                    run.text
                );
            }
        }
    }
}

/// T03-150: the pages that changed, in German and Russian (the longest texts), on a wide phone and a small window. With `SS2_IMPORT_SHOT` set to a folder the
/// images are saved there to be looked at.
#[test]
fn the_changed_import_pages_render_offscreen_in_german_and_russian() {
    use ss2_render::{RenderError, Renderer};
    let _gpu = crate::test_frames::gpu_guard();
    let mut left = Vec::new();
    for i in 0..3 {
        left.push(LeftMod {
            id: format!("InSamnity{i}"),
            reason: ss2_import::plan::LeftReason::NativeCode(Vec::new()),
        });
    }
    left.push(LeftMod {
        id: "BigOne".into(),
        reason: ss2_import::plan::LeftReason::NotEnoughSpace,
    });
    let note = mods_not_copied(&left).unwrap();
    for size in [(2400, 1080), (1280, 720)] {
        let mut renderer = match Renderer::new_offscreen(size) {
            Ok(r) => r,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        for folder in ["deu", "rus"] {
            let mut screen = ImportScreen::new(Some("Cancelled. What is already copied is kept; choosing the folder again goes on from there.".into()), true);
            screen.set_strings(ss2_ui::l10n::own_table(folder));
            screen.set_access(AccessState::NotApplicable);
            screen.set_copy_line(Some(copy_patch_line(&PresentCopy {
                patch: ss2_import::patch::newest(["Patch_02_100_800000.gro"]),
            })));
            let mut pages = vec![
                (
                    "welcome",
                    ImportView::Welcome {
                        remembered: Some("Serious Sam 2".into()),
                        unfinished: false,
                    },
                ),
                (
                    "copying",
                    ImportView::Copying(CopyView {
                        folder: "Serious Sam 2".into(),
                        fraction: 0.4,
                        headline: "Copying file 3 of 8".into(),
                        detail: "1.1 GB of 3 GB (2 already there from before)".into(),
                        pace: "45 MB a second, about a minute left".into(),
                        current: "All_PC_02.gro".into(),
                        note: Some("Not copied, because the engine does not read them: Bin (the original's Windows programs), Content (the editor files, loose levels and profiles), Sam2.log (a log of the PC game).".into()),
                        patch: vec![
                            "The folder is at patch level 2.100 (build 800000).".into(),
                            "Your copy is at patch level 2.068.".into(),
                            words::WILL_REMOVE.into(),
                        ],
                    }),
                ),
                ("done", ImportView::Done),
            ];
            for (name, view) in pages.drain(..) {
                screen.set_done_note((name == "done").then(|| note.clone()));
                screen.show(view);
                let image = renderer
                    .render_to_image(&screen.draw(), ss2_ui::theme::BACKGROUND)
                    .unwrap();
                if let Some(dir) = std::env::var_os("SS2_IMPORT_SHOT") {
                    let file = format!("t150-{name}-{folder}-{}x{}.png", size.0, size.1);
                    crate::screenshot::save_png(&Path::new(&dir).join(file), &image).unwrap();
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------------------
// A ZIP file found in the phone's storage (T03-157)

fn welcome_text(flow: &ImportFlow) -> String {
    let texts = flow.screen().draw().texts;
    texts.iter().map(|t| format!("{} ", t.text)).collect()
}

/// Polls until the welcome page is back.
fn until_welcome(flow: &mut ImportFlow) {
    let until = Instant::now() + Duration::from_secs(10);
    while !matches!(flow.screen().view(), ImportView::Welcome { .. }) {
        assert_eq!(flow.poll(), FlowEvent::None);
        assert!(Instant::now() < until, "{:?}", flow.screen().view());
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// No unpacked install, or only a copy that was cut off: the ZIP that is found is copied into the app and played.
#[test]
fn a_zip_found_on_the_phone_is_copied_into_the_app() {
    for cut_off in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("game-data");
        if cut_off {
            std::fs::create_dir_all(&copy).unwrap();
            std::fs::write(copy.join("All_PC_01.gro"), b"x").unwrap();
            std::fs::write(copy.join(UNFINISHED_MARKER), b"m").unwrap();
        }
        let setup = Setup {
            backend: phone(true, false),
            dest: copy.clone(),
        };
        let mut flow = ImportFlow::new(&setup, None, false, accepting());
        let found = cut_off.then(|| copy.clone());
        flow.set_finder(Arc::new(move || found.clone()));
        flow.set_zip_finder(Arc::new(|| Some(Arc::new(install()))));
        tap(&mut flow, "Look for the folder again");
        assert_eq!(settle(&mut flow), FlowEvent::Accepted(copy.clone()));
        assert!(copy.join("All_PC_01.gro").metadata().unwrap().len() > 1);
        assert!(!copy.join(UNFINISHED_MARKER).exists());
    }
}

/// An unpacked install is played where it is: nobody looks for a ZIP.
#[test]
fn an_unpacked_install_comes_before_a_zip() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("All_PC_01.gro"), b"x").unwrap();
    let mut flow = phone_flow(phone(true, false), Some(dir.path().to_path_buf()));
    flow.set_zip_finder(Arc::new(|| panic!("not asked")));
    tap(&mut flow, "Look for the folder again");
    let accepted = FlowEvent::Accepted(dir.path().to_path_buf());
    assert_eq!(settle(&mut flow), accepted);
}

/// The search shows a page that can be left, and says when it found nothing, also when it broke.
#[test]
fn a_search_without_a_zip_ends_on_the_welcome_page() {
    let mut flow = phone_flow(phone(true, false), None);
    flow.set_zip_finder(Arc::new(|| None));
    tap(&mut flow, "Look for the folder again");
    assert!(matches!(flow.screen().view(), ImportView::Reading { .. }));
    until_welcome(&mut flow);
    let text = welcome_text(&flow);
    assert!(text.contains("was not found on this phone"), "{text}");

    let (go, wait) = std::sync::mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    flow.set_zip_finder(Arc::new(move || {
        let _ = wait.lock().unwrap().recv();
        Some(Arc::new(install()))
    }));
    tap(&mut flow, "Look for the folder again");
    tap(&mut flow, "Cancel");
    drop(go);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(flow.poll(), FlowEvent::None);
    assert!(matches!(flow.screen().view(), ImportView::Welcome { .. }));
}

/// T03-158: *Try again* after a ZIP that was found failed looks again, since the player may have replaced the file.
#[test]
fn try_again_looks_for_the_zip_again() {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("game-data");
    let setup = Setup {
        backend: phone(true, false),
        dest: copy.clone(),
    };
    let mut flow = ImportFlow::new(&setup, None, false, accepting());
    flow.set_finder(Arc::new(|| None));
    let looks = Mutex::new(0);
    flow.set_zip_finder(Arc::new(move || {
        let mut looks = looks.lock().unwrap();
        *looks += 1;
        // The first one is damaged.
        let mut zip = install();
        if *looks == 1 {
            zip.fail_reading("All_PC_01.gro", 9);
        }
        Some(Arc::new(zip))
    }));
    tap(&mut flow, "Look for the folder again");
    assert_eq!(settle(&mut flow), FlowEvent::None);
    let failed = matches!(flow.screen().view(), ImportView::Failed { .. });
    assert!(failed, "{:?}", flow.screen().view());
    tap(&mut flow, "Try again");
    assert_eq!(settle(&mut flow), FlowEvent::Accepted(copy));
}
