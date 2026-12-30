//! The way through an update as the player sees it, without a network: the threads' answers are put in by hand.

use ss2_core::input::NavInput;
use ss2_ui::UiInput;

use super::super::tests::app;
use super::*;

fn new_version() -> Version {
    Version::parse("99.0.0").expect("a version")
}

/// An app at the original's main menu, whose thread has already answered.
fn at_the_title(answer: Option<Version>) -> App {
    let mut a = app();
    a.menu.set_original(true);
    assert_eq!(a.menu.screen(), ScreenId::Title);
    a.wizard = None;
    let (tell, told) = channel();
    tell.send(answer).expect("sent");
    a.updates = Updates {
        stage: Stage::Looking(told),
        program: None,
        fetched: None,
    };
    a
}

fn question(a: &App) -> Option<&'static str> {
    a.menu.question().map(|q| q.lines[0])
}

fn answer(a: &mut App, yes: bool) -> Vec<ss2_ui::MenuCommand> {
    if yes {
        a.menu.handle(UiInput::Nav(NavInput::Left));
    }
    a.menu.handle(UiInput::Nav(NavInput::Activate))
}

#[test]
fn a_new_version_is_offered_once_at_the_main_menu_and_a_no_is_a_no() {
    let mut a = at_the_title(Some(new_version()));
    a.step_updates();
    assert_eq!(question(&a), Some("A new version of SS2RS is out."));
    assert!(answer(&mut a, false).is_empty());
    for _ in 0..5 {
        a.step_updates();
        assert_eq!(question(&a), None);
    }
}

#[test]
fn nothing_is_asked_without_a_new_version_or_an_answer() {
    let mut a = at_the_title(None);
    a.step_updates();
    assert_eq!(question(&a), None);
    // The thread ended without a word.
    let mut a = at_the_title(None);
    a.updates.stage = Stage::Looking(channel().1);
    a.step_updates();
    assert!(matches!(a.updates.stage, Stage::Idle));
}

#[test]
fn a_level_a_list_or_another_question_is_not_disturbed() {
    let mut a = at_the_title(Some(new_version()));
    a.state.scene = Scene::Playing;
    a.step_updates();
    assert_eq!(question(&a), None);
    a.state.scene = Scene::Menu;
    a.menu.ask(Question::QuitProgram);
    a.step_updates();
    assert_eq!(question(&a), Some("Are you serious?"));
    answer(&mut a, false);
    a.step_updates();
    assert_eq!(question(&a), Some("A new version of SS2RS is out."));
}

#[test]
fn a_finished_download_offers_the_restart_and_yes_ends_the_program() {
    let mut a = at_the_title(None);
    let (tell, told) = channel();
    a.updates.stage = Stage::Fetching(new_version(), told);
    a.updates.program = Some("no such folder/ss2-app".into());
    a.step_updates();
    assert_eq!(question(&a), None);
    assert_eq!(
        a.updates.line().as_deref(),
        Some("Getting SS2RS 99.0.0: 0.0 MB")
    );
    tell.send(Ok(())).expect("sent");
    a.step_updates();
    assert_eq!(a.updates.line(), None);
    assert_eq!(question(&a), Some("The new version is ready."));
    assert_eq!(
        answer(&mut a, true),
        vec![ss2_ui::MenuCommand::RestartProgram]
    );
    assert!(!a.exit);
}

#[test]
fn on_a_phone_the_question_says_the_downloaded_file_must_be_opened() {
    // No program of its own to replace: the answer only opens the download, and the question says what is left to do.
    let mut a = at_the_title(Some(new_version()));
    assert!(a.updates.program.is_none());
    a.step_updates();
    let lines = a.menu.question().expect("a question").lines;
    let text = lines.join(" ");
    assert!(text.contains("open the downloaded file"), "{text}");
    assert!(text.contains("saves and settings are kept"), "{text}");
    assert_eq!(lines.last(), Some(&"Download it now?"));
    assert_eq!(answer(&mut a, true), vec![ss2_ui::MenuCommand::UpdateGame]);
}

#[test]
fn on_a_pc_the_question_stays_the_short_one() {
    let mut a = at_the_title(Some(new_version()));
    a.updates.program = Some("no such folder/ss2-app".into());
    a.step_updates();
    assert_eq!(
        a.menu.question().expect("a question").lines,
        ["A new version of SS2RS is out.", "Download it now?"]
    );
}

/// T10-199: a machine without a graphics driver is told so at the main menu, once; not in the setup or over a movie, where it would pass unread.
#[test]
fn a_picture_drawn_by_the_processor_is_explained_once() {
    let mut a = at_the_title(None);
    a.tell_of_a_slow_picture();
    assert!(a.notice.is_none(), "a graphics card draws it");
    a.slow_picture = true;
    a.state.scene = Scene::Playing;
    a.tell_of_a_slow_picture();
    assert!(a.notice.is_none(), "not yet");
    a.state.scene = Scene::Menu;
    a.tell_of_a_slow_picture();
    let (text, _) = a.notice.take().expect("told");
    assert!(text.contains("driver"), "{text}");
    a.tell_of_a_slow_picture();
    assert!(a.notice.is_none(), "once");
}
