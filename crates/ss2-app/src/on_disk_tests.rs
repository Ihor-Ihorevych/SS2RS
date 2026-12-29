//! T10-193: what the files hold while a countdown or the command line has something else in force.

use super::*;

fn borderless_game() -> GameSettings {
    let mut game = GameSettings::default();
    game.video.window_mode = WindowMode::Borderless;
    game.video.resolution = (1280, 720);
    game
}

#[test]
fn a_countdown_keeps_the_old_display_in_both_files_until_it_is_answered() {
    let settings = Settings::default();
    let mut disk = OnDisk::nothing(&settings);
    // the player had a window of 1600x900, and asked for borderless at 1280x720 (the countdown is open)
    let mut old = GameSettings::default();
    old.video.resolution = (1600, 900);
    let new = borderless_game();
    disk.hold_display(Display::of(&old));
    assert!(disk.is_holding());
    let mut core = settings.clone();
    new.write_core(&mut core);
    assert!(core.fullscreen, "in force: the new mode");
    assert!(
        !disk.core(&core, &new).fullscreen,
        "settings.toml keeps the window"
    );
    let text = disk.options_text(&new);
    assert!(text.contains("window_mode = \"windowed\""), "{text}");
    assert!(text.contains("resolution = \"1600x900\""), "{text}");
    // another change under the same countdown does not move what is held
    disk.hold_display(Display::of(&new));
    assert!(
        disk.options_text(&new)
            .contains("resolution = \"1600x900\"")
    );
    // kept: the files hold the new display
    assert!(disk.release_display());
    assert!(!disk.is_holding());
    assert!(disk.core(&core, &new).fullscreen);
    let text = disk.options_text(&new);
    assert!(text.contains("window_mode = \"borderless\""), "{text}");
    assert!(text.contains("resolution = \"1280x720\""), "{text}");
    assert!(!disk.release_display(), "nothing was held any more");
}

#[test]
fn a_held_display_leaves_the_other_options_of_the_same_save_alone() {
    let mut disk = OnDisk::nothing(&Settings::default());
    let old = GameSettings::default();
    let mut new = borderless_game();
    new.video.fov = 95.0;
    disk.hold_display(Display::of(&old));
    let text = disk.options_text(&new);
    assert!(text.contains("fov = \"95\""), "{text}");
}

#[test]
fn the_monitor_is_held_with_the_display() {
    let mut disk = OnDisk::nothing(&Settings::default());
    let old = GameSettings::default();
    let mut new = borderless_game();
    new.video.monitor = "Side".to_owned();
    disk.hold_display(Display::of(&old));
    assert!(!disk.options_text(&new).contains("monitor"));
    disk.release_display();
    assert!(disk.options_text(&new).contains("monitor = \"Side\""));
}

#[test]
fn a_command_line_value_stays_out_of_the_file_until_the_player_changes_it() {
    let file = Settings::default();
    let mut forced = file.clone();
    forced.vsync = false;
    forced.master_volume = 0.1;
    let mut disk = OnDisk::new(
        file.clone(),
        forced.clone(),
        WindowMode::Windowed,
        WindowMode::Windowed,
    );
    let game = GameSettings::from_core(&forced);
    // any other option is saved: the file keeps its own vsync and volume
    let saved = disk.core(&forced, &game);
    assert!(saved.vsync && (saved.master_volume - file.master_volume).abs() < f32::EPSILON);
    // the player moves the master volume: that one is theirs from now on, and vsync is still the run's
    let mut moved = forced.clone();
    moved.master_volume = 0.5;
    let saved = disk.core(&moved, &game);
    assert!(saved.vsync);
    assert!((saved.master_volume - 0.5).abs() < f32::EPSILON);
    // and it stays theirs when they go back to the value of the command line
    let saved = disk.core(&forced, &game);
    assert!((saved.master_volume - 0.1).abs() < f32::EPSILON);
    assert!(saved.vsync);
    // a value the command line did not touch is written as it is
    let mut other = forced.clone();
    other.music_volume = 0.2;
    assert!((disk.core(&other, &game).music_volume - 0.2).abs() < f32::EPSILON);
}

#[test]
fn a_command_line_fullscreen_is_no_mode_on_disk_until_the_player_picks_one() {
    // the file has a window; `--set fullscreen=on` made it borderless for this run
    let file = Settings::default();
    let forced = Settings {
        fullscreen: true,
        ..file.clone()
    };
    let mut disk = OnDisk::new(
        file,
        forced.clone(),
        WindowMode::Windowed,
        WindowMode::Borderless,
    );
    let game = borderless_game();
    assert!(!disk.core(&forced, &game).fullscreen);
    let text = disk.options_text(&game);
    assert!(text.contains("window_mode = \"windowed\""), "{text}");
    // the player chooses exclusive: that is written
    let mut chosen = game.clone();
    chosen.video.window_mode = WindowMode::Exclusive;
    let text = disk.options_text(&chosen);
    assert!(text.contains("window_mode = \"exclusive\""), "{text}");
    // and borderless chosen afterwards is theirs too
    let text = disk.options_text(&game);
    assert!(text.contains("window_mode = \"borderless\""), "{text}");
}

#[test]
fn a_command_line_rule_is_for_this_run_only() {
    let file = GameSettings::default();
    let forced = file.with_rule("infinite_ammo", "on").unwrap();
    let mut disk = OnDisk::nothing(&Settings::default());
    disk.force_rules(&file, &forced);
    let text = disk.options_text(&forced);
    assert!(text.contains("infinite_ammo = \"off\""), "{text}");
    // the player switches it off and on again in the menu: theirs
    let theirs = forced.with_rule("infinite_ammo", "off").unwrap();
    disk.options_text(&theirs);
    let text = disk.options_text(&forced);
    assert!(text.contains("infinite_ammo = \"on\""), "{text}");
}
