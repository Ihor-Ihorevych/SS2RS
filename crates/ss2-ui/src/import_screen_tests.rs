use super::*;
use crate::geometry::CANVAS_H;

fn tap(screen: &mut ImportScreen, p: Vec2) -> Option<ImportCommand> {
    screen.handle(UiInput::PointerPressed(p));
    screen.handle(UiInput::PointerReleased(p))
}

fn center(r: Rect) -> Vec2 {
    Vec2 {
        x: r.x + r.w / 2.0,
        y: r.y + r.h / 2.0,
    }
}

fn button(screen: &ImportScreen, label: &str) -> Rect {
    screen
        .buttons()
        .into_iter()
        .find(|(l, _)| *l == label)
        .unwrap_or_else(|| panic!("no button {label}"))
        .1
}

fn every_view() -> Vec<ImportView> {
    vec![
        ImportView::Welcome {
            remembered: None,
            unfinished: false,
        },
        ImportView::Welcome {
            remembered: Some("Serious Sam 2".into()),
            unfinished: false,
        },
        ImportView::Picking,
        ImportView::Reading { folder: "x".into() },
        ImportView::Copying(CopyView {
            fraction: 0.4,
            ..CopyView::default()
        }),
        ImportView::Verifying,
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
    ]
}

#[test]
fn a_tap_on_the_big_button_picks() {
    let mut s = ImportScreen::new(None, false);
    let pick = button(&s, "Choose game folder");
    assert_eq!(tap(&mut s, center(pick)), Some(ImportCommand::Pick));
}

#[test]
fn a_finger_that_slides_off_a_button_does_nothing() {
    let mut s = ImportScreen::new(None, true);
    let pick = button(&s, "Choose game folder");
    s.handle(UiInput::PointerPressed(center(pick)));
    let quit = button(&s, "Quit");
    assert_eq!(s.handle(UiInput::PointerReleased(center(quit))), None);
    assert_eq!(s.handle(UiInput::PointerReleased(center(pick))), None);
}

#[test]
fn every_button_is_big_enough_for_a_finger_and_inside_the_canvas() {
    for view in every_view() {
        for can_type in [false, true] {
            let mut s = ImportScreen::new(None, can_type);
            s.show(view.clone());
            let buttons = s.buttons();
            for (label, r) in &buttons {
                assert!(r.h >= 110.0 && r.w >= 500.0, "{label}: {r:?}");
                assert!(r.x >= 0.0 && r.y >= 0.0, "{label}");
                assert!(
                    r.x + r.w <= CANVAS_W && r.y + r.h <= CANVAS_H,
                    "{label}: {r:?}"
                );
            }
            for (i, (a, ra)) in buttons.iter().enumerate() {
                for (b, rb) in &buttons[i + 1..] {
                    let apart = ra.x + ra.w <= rb.x
                        || rb.x + rb.w <= ra.x
                        || ra.y + ra.h <= rb.y
                        || rb.y + rb.h <= ra.y;
                    assert!(apart, "{a} and {b} overlap");
                }
            }
        }
    }
}

#[test]
fn the_screen_without_the_wizard_has_pick_and_quit_only() {
    let s = ImportScreen::new(None, false);
    let labels: Vec<_> = s.buttons().iter().map(|(l, _)| *l).collect();
    assert_eq!(labels, ["Choose game folder", "Quit"]);
    let with = ImportScreen::new(None, true);
    let labels: Vec<_> = with.buttons().iter().map(|(l, _)| *l).collect();
    assert_eq!(labels, ["Choose game folder", "Type a path", "Quit"]);
}

#[test]
fn the_remembered_folder_adds_a_button() {
    let mut s = ImportScreen::new(None, false);
    s.show(ImportView::Welcome {
        remembered: Some("Sam".into()),
        unfinished: false,
    });
    let labels: Vec<_> = s.buttons().iter().map(|(l, _)| *l).collect();
    assert_eq!(labels, ["Choose game folder", "Import again", "Quit"]);
    let r = button(&s, "Import again");
    assert_eq!(tap(&mut s, center(r)), Some(ImportCommand::UseRemembered));
}

#[test]
fn a_copy_that_was_cut_off_is_offered_to_go_on() {
    for access in [AccessState::NotApplicable, AccessState::Needed] {
        let mut s = ImportScreen::new(None, false);
        s.set_access(access);
        s.show(ImportView::Welcome {
            remembered: Some("Sam".into()),
            unfinished: true,
        });
        let r = button(&s, "Continue copying");
        assert!(s.buttons().iter().all(|(l, _)| *l != "Import again"));
        let said: String = s
            .draw()
            .texts
            .iter()
            .map(|t| format!("{} ", t.text))
            .collect();
        assert!(said.contains("\"Sam\" was not finished"), "{said}");
        // A pad or a keyboard has it in hand at once.
        assert_eq!(
            s.handle(UiInput::Nav(NavInput::Activate)),
            Some(ImportCommand::UseRemembered)
        );
        assert_eq!(tap(&mut s, center(r)), Some(ImportCommand::UseRemembered));
    }
}

#[test]
fn the_first_back_points_at_quit_and_the_second_quits() {
    let mut s = ImportScreen::new(None, true);
    assert_eq!(s.handle(UiInput::Nav(NavInput::Back)), None);
    assert_eq!(
        s.handle(UiInput::Nav(NavInput::Activate)),
        Some(ImportCommand::Quit)
    );
    assert_eq!(
        s.handle(UiInput::Nav(NavInput::Back)),
        Some(ImportCommand::Quit)
    );
}

#[test]
fn back_cancels_a_running_import_and_leaves_a_failure() {
    let mut s = ImportScreen::new(None, false);
    for view in [
        ImportView::Picking,
        ImportView::Reading { folder: "x".into() },
        ImportView::Copying(CopyView::default()),
    ] {
        s.show(view);
        assert_eq!(
            s.handle(UiInput::Nav(NavInput::Back)),
            Some(ImportCommand::Cancel)
        );
    }
    s.show(ImportView::Failed {
        message: "m".into(),
        hint: "h".into(),
        can_retry: true,
    });
    assert_eq!(
        s.handle(UiInput::Nav(NavInput::Back)),
        Some(ImportCommand::Back)
    );
    s.show(ImportView::Verifying);
    assert_eq!(s.handle(UiInput::Nav(NavInput::Back)), None);
    assert_eq!(s.handle(UiInput::Nav(NavInput::Activate)), None);
}

#[test]
fn a_failure_offers_try_again_only_when_it_can() {
    let mut s = ImportScreen::new(None, false);
    s.show(ImportView::Failed {
        message: "m".into(),
        hint: "h".into(),
        can_retry: true,
    });
    let r = button(&s, "Try again");
    assert_eq!(tap(&mut s, center(r)), Some(ImportCommand::Retry));
    s.show(ImportView::Failed {
        message: "m".into(),
        hint: "h".into(),
        can_retry: false,
    });
    let labels: Vec<_> = s.buttons().iter().map(|(l, _)| *l).collect();
    assert_eq!(labels, ["Back"]);
}

#[test]
fn numbers_changing_keep_the_focus_and_a_new_screen_resets_it() {
    let mut s = ImportScreen::new(None, true);
    s.handle(UiInput::Nav(NavInput::Down));
    s.show(ImportView::Welcome {
        remembered: None,
        unfinished: false,
    });
    assert_eq!(s.focus, 1);
    s.show(ImportView::Picking);
    assert_eq!(s.focus, 0);
}

#[test]
fn the_quit_button_can_be_renamed() {
    let mut s = ImportScreen::new(None, false);
    s.set_quit_label("Back to Menu");
    assert!(s.buttons().iter().any(|(l, _)| *l == "Back to Menu"));
}

#[test]
fn every_screen_draws_inside_the_canvas_and_never_too_much_text() {
    for access in [
        AccessState::NotApplicable,
        AccessState::Needed,
        AccessState::Granted,
    ] {
        for view in every_view() {
            for can_type in [true, false] {
                let mut s = ImportScreen::new(Some("m".repeat(500)), can_type);
                s.set_access(access);
                s.show(view.clone());
                let list = s.draw();
                for run in &list.texts {
                    assert!(
                        run.pos.y >= 0.0 && run.pos.y + run.size <= CANVAS_H,
                        "{:?}",
                        run.text
                    );
                    assert!(run.text.chars().count() <= 200, "{:?}", run.text);
                }
                for (label, r) in s.buttons() {
                    assert!(r.y >= 0.0 && r.y + r.h <= CANVAS_H, "{label} {r:?}");
                }
            }
        }
    }
}

#[test]
fn the_phone_welcome_asks_for_access_first_and_names_the_folder() {
    let mut s = ImportScreen::new(None, false);
    s.set_access(AccessState::Needed);
    let labels: Vec<_> = s.buttons().iter().map(|(l, _)| *l).collect();
    assert_eq!(
        labels,
        ["Allow access to all files", "Choose game folder", "Quit"]
    );
    let allow = button(&s, "Allow access to all files");
    assert_eq!(tap(&mut s, center(allow)), Some(ImportCommand::AllowAccess));
    let text: String = s.draw().texts.iter().map(|t| t.text.to_string()).collect();
    assert!(text.contains(PHONE_FOLDER), "{text}");
    assert!(text.contains("Allow access"), "{text}");

    s.set_access(AccessState::Granted);
    let labels: Vec<_> = s.buttons().iter().map(|(l, _)| *l).collect();
    assert_eq!(
        labels,
        ["Look for the folder again", "Choose game folder", "Quit"]
    );
    let again = button(&s, "Look for the folder again");
    assert_eq!(tap(&mut s, center(again)), Some(ImportCommand::Rescan));
}

#[test]
fn the_phone_welcome_keeps_import_again_beside_the_picker() {
    let mut s = ImportScreen::new(None, false);
    s.set_access(AccessState::Needed);
    s.show(ImportView::Welcome {
        remembered: Some("Sam".into()),
        unfinished: false,
    });
    let labels: Vec<_> = s.buttons().iter().map(|(l, _)| *l).collect();
    assert_eq!(
        labels,
        [
            "Allow access to all files",
            "Choose game folder",
            "Import again",
            "Quit"
        ]
    );
}

#[test]
fn without_a_phone_there_is_no_access_button() {
    let s = ImportScreen::new(None, true);
    assert_eq!(s.access(), AccessState::NotApplicable);
    assert!(
        s.buttons()
            .iter()
            .all(|(l, _)| !l.contains("access") && !l.contains("again"))
    );
}

#[test]
fn the_bar_is_as_long_as_the_fraction() {
    let mut s = ImportScreen::new(None, false);
    let view = |fraction| {
        ImportView::Copying(CopyView {
            folder: "f".into(),
            fraction,
            headline: "Copying file 1 of 3".into(),
            detail: "1 GB of 3 GB".into(),
            pace: "45 MB a second, about a minute left".into(),
            current: "All_PC_01.gro".into(),
            note: Some("Not copied: Bin, Content".into()),
        })
    };
    s.show(view(0.5));
    let list = s.draw();
    let widths: Vec<f32> = list.quads.iter().map(|q| q.rect.w).collect();
    assert!(
        widths
            .iter()
            .any(|w| (*w - (CANVAS_W - 520.0) / 2.0).abs() < 0.01),
        "{widths:?}"
    );
    s.show(view(0.0));
    assert_eq!(
        s.draw().quads.len(),
        2,
        "a track and the cancel button, no fill"
    );
    s.show(view(7.0));
    assert!(s.draw().texts.iter().any(|t| t.text == "100%"));
}

#[test]
fn every_button_label_is_centred_on_its_own_button() {
    for view in every_view() {
        let mut s = ImportScreen::new(None, true);
        s.show(view);
        let list = s.draw();
        for (label, r) in s.buttons() {
            let want = r.x + r.w / 2.0;
            assert!(
                list.texts.iter().any(|t| t.text == label
                    && (t.pos.x - want).abs() < 0.01
                    && t.align == TextAlign::Center),
                "{label} is not centred on its button"
            );
        }
    }
}
