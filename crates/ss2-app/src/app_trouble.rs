//! What the app does when the machine under it changes or fails in play (T03-101): the graphics card that stopped for good.

#[cfg(test)]
use super::saves::QUICK_SAVE;
use super::{App, Phase};

impl App {
    /// The renderer cannot go on (the device was lost and could not be made again, the surface stays unusable, a level cannot
    /// be put on the card again): end the program, but first save the game in play as F6 does, and leave a plain message for
    /// the player (`failure::graphics_stopped`) in place of the renderer's words. Rebuilding the whole level after a
    /// device that will not come back is not attempted.
    ///
    /// Only a level that was already on the screen is saved: one that was never shown has nothing to lose, and its fresh start
    /// must not replace the player's real quick save. The save is the quick save's own file, whose predecessor the writer keeps
    /// as a backup; a co-op client has none to write (the host's game is not its own), a player who is dead cannot be saved.
    pub(super) fn stop_for_graphics(&mut self, error: &str) {
        tracing::error!("the graphics stopped for good: {error}");
        let shown = matches!(&self.phase, Some(Phase::Playing(p)) if p.uploaded.is_some());
        let saved = shown.then(|| {
            let saved = self.write_save_with(self.quick_file(), "", false).is_ok();
            crate::save_writer::flush();
            saved
        });
        self.failure = Some(crate::failure::graphics_stopped(
            error,
            saved,
            self.hosting_coop(),
        ));
        self.exit = true;
    }

    /// The graphics card has no room for the level that was being put on it (T04-157): not a card that stopped, so the game goes on.
    /// The level is given up as one that cannot be read is (the list of levels, with the reason over it), and the player is
    /// told what to lower. Nothing of the level was shown, so there is nothing to save.
    pub(super) fn leave_for_lack_of_room(&mut self, error: &str) {
        tracing::error!("the level does not fit the graphics card: {error}");
        let name = match &self.phase {
            Some(Phase::Playing(p)) => p.name.clone(),
            _ => String::new(),
        };
        self.sound.end_level(false);
        self.stop_statistics_loop();
        self.level_end = None;
        self.pending_load = None;
        self.autosave_due = false;
        self.close_slots();
        self.drop_pending_carry();
        if self.coop.as_ref().is_some_and(|c| c.is_client()) {
            self.coop_leave = Some(no_room_failure(&name));
        }
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.clear_world();
        }
        self.capture_cursor(false);
        let mut picker = self.new_picker();
        picker.set_note(&no_room_failure(&name));
        self.phase = Some(Phase::Picking(picker));
    }

    /// What the renderer made cheaper because the card ran short of memory in play (a sentence each, once): the player is told.
    pub(super) fn tell_memory_notes(&mut self) {
        let notes = self
            .renderer
            .as_mut()
            .map(ss2_render::Renderer::take_memory_notes)
            .unwrap_or_default();
        for text in notes {
            self.save_problem(&text);
        }
    }
}

/// Whether an upload failed because the graphics card has no room for it (`ss2_render::RenderError::OutOfMemory`), not because
/// it stopped.
pub(super) fn is_no_room(error: &str) -> bool {
    error.contains(ss2_render::NO_ROOM)
}

/// What the level list says when the graphics card had no room for the level `name` (T04-157): one line over the list.
pub(super) fn no_room_failure(name: &str) -> String {
    format!(
        "{name} does not fit in the graphics memory: lower the Texture detail in the video options."
    )
}

/// What the level list says when the level `name` (its id `id`) did not load (T03-102): `error` is the loader's, which
/// names the level by its id again.
pub(super) fn level_failure(name: &str, id: &str, error: &str) -> String {
    let reason = error
        .strip_prefix(&format!("cannot load {id}: "))
        .unwrap_or(error);
    format!("{name} could not be loaded: {reason}")
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::super::Scene;
    use super::super::tests::{app, until_playing};
    use super::*;
    use crate::play::TEST_ROOM_ID;
    use ss2_platform_api::{
        AppHandler, FrameInfo, InputEvent, LifecycleEvent, MouseButton, PlatformEvent,
    };

    /// One frame of `delta`, as the platform's loop makes it.
    fn frame(a: &mut App, delta: Duration) {
        a.frame(&FrameInfo { index: 1, delta });
    }

    fn event(a: &mut App, event: impl Into<PlatformEvent>) {
        let _ = a.event(event.into());
    }

    fn playing_with_a_save_folder() -> (App, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let mut a = app();
        a.save_dir = Some(dir.path().to_path_buf());
        a.start_level = Some(TEST_ROOM_ID.to_string());
        until_playing(&mut a);
        // A window shows the level on the card; a headless test has no card to upload it to.
        if let Some(Phase::Playing(p)) = &mut a.phase {
            p.uploaded = Some(0);
        }
        (a, dir)
    }

    #[test]
    fn a_graphics_card_that_stops_for_good_saves_the_game_and_ends_with_a_plain_message() {
        let (mut a, dir) = playing_with_a_save_folder();
        a.stop_for_graphics("rendering failed: GPU device lost: reset");
        assert!(a.exit, "the program ends");
        let message = a.failure.clone().expect("a message");
        assert!(message.contains("saved just now"), "{message}");
        assert!(message.contains("device lost"), "{message}");
        let saved = dir.path().join(QUICK_SAVE);
        assert!(saved.is_file(), "the quick save was written");
        assert!(
            ss2_game::save_game::SaveGame::read(&saved).is_ok(),
            "and it can be read again"
        );
    }

    #[test]
    fn a_level_the_card_has_no_room_for_goes_back_to_the_list_with_a_sentence_and_the_game_goes_on()
    {
        let (mut a, dir) = playing_with_a_save_folder();
        let error = format!(
            "cannot upload Test room: {}: world mesh vertices, 3.2 MiB",
            ss2_render::NO_ROOM
        );
        assert!(is_no_room(&error));
        assert!(!is_no_room("rendering failed: GPU device lost"));
        a.leave_for_lack_of_room(&error);
        assert!(!a.exit, "the program does not end");
        assert!(
            a.failure.is_none(),
            "and says nothing of a card that stopped"
        );
        match &a.phase {
            Some(Phase::Picking(picker)) => {
                let note = picker.note().expect("a sentence over the list");
                assert!(
                    note.contains("Texture detail") && note.contains("graphics memory"),
                    "{note}"
                );
            }
            _ => panic!("the list of levels"),
        }
        assert!(
            !dir.path().join(QUICK_SAVE).exists(),
            "nothing was shown, nothing is saved"
        );
    }

    /// A host whose card has no room for the level goes back to its list as a host whose level could not be read does: it keeps its
    /// co-op game (and its players, who wait while it chooses) and is not made to leave it, as a guest is.
    #[test]
    fn a_host_whose_card_has_no_room_goes_back_to_its_list_and_keeps_the_game() {
        let (mut a, _dir) = playing_with_a_save_folder();
        let args = crate::coop_runtime::CoopArgs {
            role: crate::coop_runtime::CoopRole::Host { port: 0 },
            name: "Host".into(),
            dedicated: false,
            max_players: None,
            password: String::new(),
        };
        a.enter_coop(crate::coop_app::CoopApp::start(&args, TEST_ROOM_ID).unwrap());
        a.leave_for_lack_of_room(&format!("cannot upload: {}: a mesh", ss2_render::NO_ROOM));
        assert!(
            matches!(a.phase, Some(Phase::Picking(_))),
            "the list of levels"
        );
        assert!(
            a.coop.as_ref().is_some_and(|c| !c.is_client()),
            "still the host of the game"
        );
        assert!(a.coop_leave.is_none(), "a host is not sent out of the game");
        assert!(!a.exit && a.failure.is_none());
    }

    /// The frame loop's own answer to a card that has no room for a level: the player is back at the list with a plain sentence,
    /// and the program goes on (a card that is lost is the other case, above). The card is not filled: what is over a byte is
    /// refused as out of memory in our own code.
    #[test]
    fn a_level_the_card_refuses_is_left_by_the_frame_loop_and_the_program_goes_on() {
        let _gpu = crate::test_frames::gpu_guard();
        let Ok(mut renderer) = ss2_render::Renderer::new_offscreen((160, 100)) else {
            eprintln!("SKIPPED (no GPU adapter)");
            return;
        };
        renderer.set_offscreen_frames(true);
        let mut a = app();
        a.renderer = Some(renderer);
        a.stats = Some(crate::frame_stats::FrameStats::new());
        let _small = ss2_render::pretend_small_card(1);
        a.start_level = Some(TEST_ROOM_ID.to_string());
        let until = Instant::now() + Duration::from_secs(30);
        while !matches!(a.phase, Some(Phase::Picking(_))) {
            assert!(Instant::now() < until, "the list of levels never came back");
            assert!(!a.exit, "a card with no room must not end the program");
            frame(&mut a, Duration::from_millis(16));
            // A window would draw the frame; this one is drawn by hand.
            a.redraw();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(a.failure.is_none());
        let Some(Phase::Picking(picker)) = &a.phase else {
            unreachable!();
        };
        let note = picker.note().expect("a sentence over the list");
        assert!(note.contains("graphics memory"), "{note}");
    }

    #[test]
    fn a_level_that_does_not_load_says_why_once() {
        assert_eq!(
            level_failure(
                "Jungle",
                "1_1_jungle",
                "cannot load 1_1_jungle: file not found"
            ),
            "Jungle could not be loaded: file not found"
        );
        assert_eq!(
            level_failure(
                "Jungle",
                "1_1_jungle",
                "the loading thread stopped without a result"
            ),
            "Jungle could not be loaded: the loading thread stopped without a result"
        );
    }

    #[test]
    fn a_level_that_was_never_shown_does_not_overwrite_the_players_save() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = app();
        a.save_dir = Some(dir.path().to_path_buf());
        // At the menu: no level is in play.
        a.stop_for_graphics("cannot start");
        assert!(a.exit);
        assert!(
            !a.failure.clone().unwrap().contains("saved"),
            "nothing to say about a save"
        );
        assert!(!dir.path().join(QUICK_SAVE).exists());
    }

    #[test]
    fn a_save_that_cannot_be_written_is_told_and_does_not_stop_the_ending() {
        let (mut a, dir) = playing_with_a_save_folder();
        // A folder stands where the file has to go.
        std::fs::create_dir(dir.path().join(QUICK_SAVE)).unwrap();
        a.stop_for_graphics("x");
        assert!(a.exit);
        let message = a.failure.clone().unwrap();
        assert!(message.contains("could not be saved"), "{message}");
    }

    /// The level's own clock, as the statistics' time counts it.
    fn level_time(a: &App) -> f32 {
        match &a.phase {
            Some(Phase::Playing(p)) => p.session.stats().time,
            _ => panic!("not playing"),
        }
    }

    #[test]
    fn a_stall_of_ten_minutes_is_not_played_to_its_end() {
        let (mut a, _dir) = playing_with_a_save_folder();
        frame(&mut a, Duration::from_millis(16));
        let before = level_time(&a);
        // The machine slept, or a debugger held the program.
        frame(&mut a, Duration::from_secs(600));
        let played = level_time(&a) - before;
        assert!(
            played > 0.0 && played <= 0.11,
            "a frame of ten minutes advanced the level by {played} s"
        );
        frame(&mut a, Duration::from_millis(16));
        let after = level_time(&a) - before;
        assert!(
            after < 0.2,
            "and the frames after it are ordinary ones: {after}"
        );
    }

    #[test]
    fn a_minimised_window_holds_the_level_until_the_player_is_back_and_goes_on() {
        let (mut a, _dir) = playing_with_a_save_folder();
        frame(&mut a, Duration::from_millis(16));
        assert_eq!(a.state.scene, Scene::Playing);
        event(
            &mut a,
            LifecycleEvent::Resized {
                width: 0,
                height: 0,
            },
        );
        frame(&mut a, Duration::from_millis(16));
        assert_eq!(a.state.scene, Scene::Menu, "the pause menu holds the level");
        let held = level_time(&a);
        for _ in 0..30 {
            frame(&mut a, Duration::from_millis(50));
        }
        assert_eq!(level_time(&a), held, "no time passes behind the task bar");
        // Restored: it stays held, as after Escape, until the player resumes it.
        event(
            &mut a,
            LifecycleEvent::Resized {
                width: 1280,
                height: 720,
            },
        );
        frame(&mut a, Duration::from_millis(16));
        assert_eq!(a.state.scene, Scene::Menu);
        assert!(!a.minimised);
    }

    #[test]
    fn a_level_that_finishes_loading_behind_the_task_bar_starts_held() {
        let mut a = app();
        event(
            &mut a,
            LifecycleEvent::Resized {
                width: 0,
                height: 0,
            },
        );
        a.start_level = Some(TEST_ROOM_ID.to_string());
        let until = Instant::now() + Duration::from_secs(20);
        while !matches!(a.phase, Some(Phase::Playing(_))) || a.entering() {
            assert!(Instant::now() < until, "the level never finished loading");
            frame(&mut a, Duration::from_millis(16));
            std::thread::sleep(Duration::from_millis(5));
        }
        let t = level_time(&a);
        for _ in 0..10 {
            frame(&mut a, Duration::from_millis(16));
        }
        assert_eq!(
            a.state.scene,
            Scene::Menu,
            "the level waits behind the menu"
        );
        assert_eq!(level_time(&a), t);
    }

    #[test]
    fn the_mouse_is_taken_again_when_the_focus_comes_back_to_a_level() {
        let (mut a, _dir) = playing_with_a_save_folder();
        frame(&mut a, Duration::from_millis(16));
        // The platform lets go of the mouse when the focus goes.
        event(&mut a, LifecycleEvent::FocusChanged(false));
        a.cursor_captured.set(false);
        assert_eq!(
            a.state.scene,
            Scene::Playing,
            "a PC goes on in a window behind another"
        );
        event(&mut a, LifecycleEvent::FocusChanged(true));
        assert!(a.cursor_captured.get(), "the mouse is the game's again");
    }

    #[test]
    fn a_trigger_held_as_the_focus_goes_does_not_go_on_firing() {
        let (mut a, _dir) = playing_with_a_save_folder();
        frame(&mut a, Duration::from_millis(16));
        event(
            &mut a,
            InputEvent::MouseButton {
                button: MouseButton::Left,
                pressed: true,
            },
        );
        assert!(a.controls.fire_held(), "the button is down");
        event(&mut a, LifecycleEvent::FocusChanged(false));
        assert!(
            !a.controls.fire_held(),
            "its release is never sent to a window that has lost the focus"
        );
    }
}
