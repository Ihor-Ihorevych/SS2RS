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
    // The picker and the first look at the folder lose nothing, so Back cancels them at once.
    for view in [
        ImportView::Picking,
        ImportView::Reading { folder: "x".into() },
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

fn copying(fraction: f32) -> ImportView {
    ImportView::Copying(CopyView {
        folder: "Serious Sam 2".into(),
        fraction,
        headline: "Copying file 2 of 5".into(),
        detail: "2.4 GB of 3.1 GB".into(),
        pace: "45 MB a second".into(),
        current: "All_PC_02.gro".into(),
        note: Some("Left behind: Bin".into()),
        patch: Vec::new(),
    })
}

fn labels(s: &ImportScreen) -> Vec<&'static str> {
    s.buttons().iter().map(|(l, _)| *l).collect()
}

fn drawn_text(s: &ImportScreen) -> String {
    s.draw()
        .texts
        .iter()
        .map(|t| format!("{}\n", t.text))
        .collect()
}

#[test]
fn the_first_back_during_a_copy_asks_and_only_stop_cancels() {
    let mut s = ImportScreen::new(None, false);
    s.show(copying(0.8));
    assert_eq!(labels(&s), ["Cancel"]);
    // A swipe at 80 percent: no command, a question.
    assert_eq!(s.handle(UiInput::Nav(NavInput::Back)), None);
    assert_eq!(labels(&s), ["Stop", "Go on"]);
    let text = drawn_text(&s);
    assert!(text.contains("Stop the copy?"), "{text}");
    assert!(text.contains("It can be continued later."), "{text}");
    // The bar and the copy stay; the numbers of the copy going on do not close the question.
    s.show(copying(0.81));
    assert_eq!(labels(&s), ["Stop", "Go on"]);
    // Enter on the question is "go on", the safe answer.
    assert_eq!(s.handle(UiInput::Nav(NavInput::Activate)), None);
    assert_eq!(labels(&s), ["Cancel"]);
    // Back on the question is "go on" too.
    assert_eq!(s.handle(UiInput::Nav(NavInput::Back)), None);
    assert_eq!(s.handle(UiInput::Nav(NavInput::Back)), None);
    assert_eq!(labels(&s), ["Cancel"]);
    // Only the Stop button cancels.
    assert_eq!(s.handle(UiInput::Nav(NavInput::Back)), None);
    let stop = button(&s, "Stop");
    assert_eq!(tap(&mut s, center(stop)), Some(ImportCommand::Cancel));
    assert_eq!(labels(&s), ["Cancel"]);
}

#[test]
fn the_cancel_button_of_a_copy_asks_the_same_question() {
    let mut s = ImportScreen::new(None, false);
    s.show(copying(0.3));
    let cancel = button(&s, "Cancel");
    assert_eq!(tap(&mut s, center(cancel)), None);
    assert_eq!(labels(&s), ["Stop", "Go on"]);
    let go_on = button(&s, "Go on");
    assert_eq!(tap(&mut s, center(go_on)), None);
    assert_eq!(labels(&s), ["Cancel"]);
    // Keyboard: Back, then Left to Stop, then Enter.
    s.handle(UiInput::Nav(NavInput::Back));
    s.handle(UiInput::Nav(NavInput::Left));
    assert_eq!(
        s.handle(UiInput::Nav(NavInput::Activate)),
        Some(ImportCommand::Cancel)
    );
}

#[test]
fn the_question_goes_when_the_copy_ends_and_does_not_come_back() {
    let mut s = ImportScreen::new(None, false);
    s.show(copying(0.9));
    s.handle(UiInput::Nav(NavInput::Back));
    s.show(ImportView::Verifying);
    assert!(s.buttons().is_empty());
    s.show(copying(0.1));
    assert_eq!(labels(&s), ["Cancel"]);
    s.handle(UiInput::Nav(NavInput::Back));
    s.show(ImportView::Failed {
        message: "m".into(),
        hint: "h".into(),
        can_retry: true,
    });
    s.show(copying(0.1));
    assert_eq!(labels(&s), ["Cancel"]);
}

#[test]
fn the_question_fits_a_phone_screen_and_a_finger() {
    for can_type in [false, true] {
        let mut s = ImportScreen::new(None, can_type);
        s.show(copying(0.8));
        s.handle(UiInput::Nav(NavInput::Back));
        let buttons = s.buttons();
        assert_eq!(buttons.len(), 2);
        // 120 canvas units are about a centimetre on a phone; the two answers sit side by side and do not touch.
        for (label, r) in &buttons {
            assert!(r.h >= 110.0 && r.w >= 400.0, "{label} {r:?}");
            assert!(r.x >= 0.0 && r.x + r.w <= CANVAS_W, "{label} {r:?}");
            assert!(r.y >= 0.0 && r.y + r.h <= CANVAS_H, "{label} {r:?}");
        }
        assert!(buttons[0].1.x + buttons[0].1.w < buttons[1].1.x);
        let list = s.draw();
        let top = buttons[0].1.y;
        for run in &list.texts {
            let own_button = buttons.iter().any(|(l, _)| *l == run.text);
            if !own_button {
                assert!(
                    run.pos.y >= 0.0 && run.pos.y + run.size < top,
                    "{:?} {}",
                    run.text,
                    run.pos.y
                );
            }
        }
        // The question stands apart from the bar.
        let question = list
            .texts
            .iter()
            .find(|t| t.text == "Stop the copy?")
            .unwrap();
        assert!(question.pos.y > 330.0 + 64.0, "{}", question.pos.y);
    }
}

#[test]
fn the_welcome_text_says_the_game_must_be_unpacked_and_stays_above_the_buttons() {
    for access in [
        AccessState::NotApplicable,
        AccessState::Needed,
        AccessState::Granted,
    ] {
        for (remembered, unfinished) in [
            (None, false),
            (Some("Serious Sam 2 (copy)".to_owned()), false),
            (Some("Serious Sam 2 (copy)".to_owned()), true),
        ] {
            for message in [None, Some("m".repeat(500))] {
                let mut s = ImportScreen::new(message, true);
                s.set_access(access);
                s.show(ImportView::Welcome {
                    remembered: remembered.clone(),
                    unfinished,
                });
                let list = s.draw();
                let text: String = list.texts.iter().map(|t| format!("{} ", t.text)).collect();
                assert!(text.contains("zip"), "{access:?} {text}");
                assert!(text.contains("unpacked"), "{access:?} {text}");
                // (The long made-up message at the top is cut on purpose; the explanation is not.)
                assert!(
                    list.texts
                        .iter()
                        .all(|t| t.text.starts_with('m') || !t.text.ends_with(" ...")),
                    "cut off: {access:?} {text}"
                );
                let first = s
                    .buttons()
                    .iter()
                    .map(|(_, r)| r.y)
                    .fold(f32::MAX, f32::min);
                assert!((first - 600.0).abs() < 0.5, "the buttons moved: {first}");
                for run in list.texts.iter().filter(|t| t.size <= 40.0) {
                    assert!(run.pos.y + run.size < first, "{:?} {}", run.text, run.pos.y);
                }
            }
        }
    }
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
            patch: Vec::new(),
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

/// T10-195: the screens of the import read in the chosen language, whole: every button is said in it, the welcome text is not cut, nothing is too long or
/// off the canvas, and a screen with no table reads as before.
#[test]
fn the_screens_read_in_german_and_in_russian_and_in_english_without_a_table() {
    use crate::l10n::own_table;
    let english: Vec<String> = every_view()
        .into_iter()
        .map(|view| {
            let mut s = ImportScreen::new(None, true);
            s.set_access(AccessState::Needed);
            s.show(view);
            drawn_text(&s)
        })
        .collect();
    for (folder, letters) in [("deu", "ÄÖÜäöüß"), ("rus", "")] {
        let strings = own_table(folder);
        for (i, view) in every_view().into_iter().enumerate() {
            for access in [
                AccessState::NotApplicable,
                AccessState::Needed,
                AccessState::Granted,
            ] {
                for can_type in [false, true] {
                    let mut s = ImportScreen::new(None, can_type);
                    s.set_strings(strings.clone());
                    s.set_access(access);
                    s.show(view.clone());
                    let list = s.draw();
                    let shown = drawn_text(&s);
                    for run in &list.texts {
                        let text = run.text.to_string();
                        assert!(text.chars().count() <= 200, "{folder} {text:?}");
                        assert!(
                            run.pos.y >= 0.0 && run.pos.y + run.size <= CANVAS_H,
                            "{folder} {text:?}"
                        );
                        for c in text.chars() {
                            let ok = c.is_ascii()
                                || letters.contains(c)
                                || (folder == "rus" && ('\u{410}'..='\u{44f}').contains(&c))
                                || "\u{2022}".contains(c);
                            assert!(ok, "{folder}: {c:?} in {text:?}");
                        }
                        assert!(!text.ends_with(" ..."), "{folder} cut off: {text}");
                    }
                    // Every button says its words in the language: the screen's own words are no English any more.
                    for (label, _) in s.buttons() {
                        let said = s.say(label);
                        assert_ne!(said, label, "{folder}: {label} is not translated");
                        assert!(
                            list.texts.iter().any(|t| t.text == said),
                            "{folder}: {said} is not drawn"
                        );
                    }
                    if folder == "rus" {
                        assert!(
                            shown.chars().any(|c| ('\u{410}'..='\u{44f}').contains(&c)),
                            "{shown}"
                        );
                    }
                    let _ = (i, &english);
                }
            }
        }
    }
    // With no table the screen reads as it did.
    let mut s = ImportScreen::new(None, true);
    s.set_access(AccessState::Needed);
    s.show(every_view().remove(0));
    assert_eq!(drawn_text(&s), english[0]);
}

/// T10-195: the sentences the screen is given (a failure's message and its hint) are said in the language when they are ours, and an unknown one stays.
#[test]
fn a_sentence_with_a_hole_is_said_with_its_hole_filled() {
    use crate::l10n::own_table;
    let mut s = ImportScreen::new(None, true);
    s.set_strings(own_table("rus"));
    let said = s.say(
        "Not copied, because the engine does not read them: Bin (the original's Windows programs), 3 more.",
    );
    assert!(!said.starts_with("Not copied"), "{said}");
    assert!(said.contains("Bin ("), "{said}");
    assert!(!said.contains("Windows programs"), "{said}");
    assert!(!said.contains("3 more"), "{said}");
    assert_eq!(s.say("Some text of the system"), "Some text of the system");
}

/// T03-150: the welcome page with its new sentences (the mods are copied too, the patch level of the copy) is not cut off in any language, with the
/// longest message above it, and stays above the buttons.
#[test]
fn the_welcome_page_with_the_mods_sentence_and_the_patch_level_is_not_cut_off() {
    use crate::l10n::own_table;
    let level = "Your copy is at patch level 2.100 (build 800000).";
    let mut cut = Vec::new();
    for folder in ["", "deu", "rus"] {
        for access in [
            AccessState::NotApplicable,
            AccessState::Needed,
            AccessState::Granted,
        ] {
            for (remembered, unfinished) in [
                (None, false),
                (Some("Serious Sam 2 (copy)".to_owned()), false),
                (Some("Serious Sam 2 (copy)".to_owned()), true),
            ] {
                // The longest message the flow sets is about two lines.
                for message in [None, Some("m".repeat(190))] {
                    let mut s = ImportScreen::new(message.clone(), true);
                    if !folder.is_empty() {
                        s.set_strings(own_table(folder));
                    }
                    s.set_access(access);
                    s.set_copy_line((!unfinished).then(|| level.to_owned()));
                    s.show(ImportView::Welcome {
                        remembered: remembered.clone(),
                        unfinished,
                    });
                    let list = s.draw();
                    let first = s
                        .buttons()
                        .iter()
                        .map(|(_, r)| r.y)
                        .fold(f32::MAX, f32::min);
                    let last = s
                        .buttons()
                        .iter()
                        .map(|(_, r)| r.y + r.h)
                        .fold(0.0, f32::max);
                    let said_level = s.say(level);
                    // The line about the copy is under the buttons, not over them, and on the canvas.
                    let line = list.texts.iter().find(|t| t.text == said_level);
                    assert_eq!(line.is_some(), !unfinished, "{folder:?} {access:?}");
                    if let Some(line) = line {
                        assert!(
                            line.pos.y > last && line.pos.y + line.size <= CANVAS_H,
                            "{folder:?} {access:?}: buttons end at {last}, the line is at {}",
                            line.pos.y
                        );
                    }
                    for run in list
                        .texts
                        .iter()
                        .filter(|t| t.size <= 40.0 && t.text != said_level)
                    {
                        let own_message = run.text.starts_with('m');
                        if !own_message
                            && (run.text.ends_with(" ...") || run.pos.y + run.size >= first)
                        {
                            cut.push(format!(
                                "{folder:?} {access:?} {unfinished} {} {}: {}",
                                remembered.is_some(),
                                message.is_some(),
                                run.text
                            ));
                        }
                    }
                    let text: String = list
                        .texts
                        .iter()
                        .map(|t| t.text.as_ref())
                        .collect::<Vec<_>>()
                        .join(" ");
                    assert!(text.contains(&s.say(words::MODS_TOO)), "{folder:?} {text}");
                }
            }
        }
    }
    assert!(cut.is_empty(), "{}", cut.join("\n"));
}
