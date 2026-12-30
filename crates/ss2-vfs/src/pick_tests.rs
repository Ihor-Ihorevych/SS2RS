use std::fs;
use std::path::Path;

use super::*;

fn game(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("All_PC_01.gro"), b"x").unwrap();
    fs::write(dir.join("Sam2.exe"), b"x").unwrap();
}

#[test]
fn the_game_folder_is_used_as_it_is() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("Serious Sam 2");
    game(&dir);
    assert_eq!(
        correct_pick(&dir),
        Picked {
            dir: dir.clone(),
            note: None
        }
    );
}

#[test]
fn the_anchor_is_found_in_any_case() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("g");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("all_pc_01.GRO"), b"x").unwrap();
    assert_eq!(correct_pick(&dir).note, None);
}

#[test]
fn a_file_in_the_game_means_its_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("Serious Sam 2");
    game(&dir);
    for file in ["Sam2.exe", "All_PC_01.gro"] {
        let got = correct_pick(&dir.join(file));
        assert_eq!(got.dir, dir);
        let note = got.note.unwrap();
        assert!(note.contains(file) && note.contains("its folder is used"));
    }
}

#[test]
fn a_file_beside_a_game_one_level_down_is_followed_too() {
    let tmp = tempfile::tempdir().unwrap();
    let outer = tmp.path().join("Games");
    game(&outer.join("Serious Sam 2"));
    fs::write(outer.join("readme.txt"), b"x").unwrap();
    let got = correct_pick(&outer.join("readme.txt"));
    assert_eq!(got.dir, outer.join("Serious Sam 2"));
    let note = got.note.unwrap();
    assert!(note.contains("readme.txt") && note.contains("inside the one you chose"));
}

#[test]
fn a_folder_one_level_too_high_is_followed_down() {
    let tmp = tempfile::tempdir().unwrap();
    let common = tmp.path().join("common");
    game(&common.join("Serious Sam 2"));
    fs::create_dir_all(common.join("Other Game")).unwrap();
    let got = correct_pick(&common);
    assert_eq!(got.dir, common.join("Serious Sam 2"));
    assert!(got.note.unwrap().contains("Serious Sam 2"));
}

#[test]
fn two_games_below_are_not_guessed() {
    let tmp = tempfile::tempdir().unwrap();
    game(&tmp.path().join("a"));
    game(&tmp.path().join("b"));
    let got = correct_pick(tmp.path());
    assert_eq!(got.dir, tmp.path());
    assert_eq!(got.note, None);
}

#[test]
fn a_folder_inside_the_game_goes_up_one_or_two_levels() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("Serious Sam 2");
    game(&dir);
    fs::create_dir_all(dir.join("Bin/Debug")).unwrap();
    fs::create_dir_all(dir.join("Bin/Debug/Deep/Deeper")).unwrap();
    let up1 = correct_pick(&dir.join("Bin"));
    assert_eq!(up1.dir, dir);
    assert!(up1.note.unwrap().contains("folder above, Serious Sam 2"));
    assert_eq!(correct_pick(&dir.join("Bin/Debug")).dir, dir);
    // Three levels up is too far to guess.
    let far = dir.join("Bin/Debug/Deep");
    assert_eq!(correct_pick(&far).dir, far);
}

#[test]
fn a_folder_without_the_game_is_left_for_the_check_to_explain() {
    let tmp = tempfile::tempdir().unwrap();
    let empty = tmp.path().join("Downloads");
    fs::create_dir_all(&empty).unwrap();
    assert_eq!(
        correct_pick(&empty),
        Picked {
            dir: empty.clone(),
            note: None
        }
    );
}

#[test]
fn a_missing_path_is_left_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("nope");
    assert_eq!(correct_pick(&missing).dir, missing);
    assert_eq!(correct_pick(&missing).note, None);
}

#[test]
fn a_shortcut_is_explained_and_not_followed() {
    let tmp = tempfile::tempdir().unwrap();
    let link = tmp.path().join("Serious Sam 2.LNK");
    fs::write(&link, b"x").unwrap();
    let got = correct_pick(&link);
    assert_eq!(got.dir, link);
    assert!(got.note.unwrap().contains("Open file location"));
}

#[test]
fn the_exe_in_the_bin_folder_of_a_steam_install_leads_to_the_folder_above_it() {
    // Steam's copy keeps Sam2.exe in `Bin` and the archives one level up (public forum logs of the Steam release).
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("steamapps/common/Serious Sam 2");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("All_PC_01.gro"), b"x").unwrap();
    fs::create_dir_all(root.join("Bin")).unwrap();
    fs::write(root.join("Bin/Sam2.exe"), b"x").unwrap();
    let got = correct_pick(&root.join("Bin/Sam2.exe"));
    assert_eq!(got.dir, root);
    let note = got.note.unwrap();
    assert!(
        note.contains("Sam2.exe") && note.contains("folder above, Serious Sam 2"),
        "{note}"
    );
}

/// T10-199: whoever has the game in a zip file only was told of a file All_PC_01.gro, and not to unpack it.
#[test]
fn a_packed_copy_is_to_be_unpacked() {
    let tmp = tempfile::tempdir().unwrap();
    let zip = tmp.path().join("Serious Sam 2.ZIP");
    fs::write(&zip, b"x").unwrap();
    fs::write(tmp.path().join("holiday.zip"), b"x").unwrap();
    let picked = correct_pick(&zip);
    assert_eq!(picked.dir, zip);
    let want = "The file Serious Sam 2.ZIP is a packed copy: unpack it, then choose the folder it was unpacked to.";
    assert_eq!(picked.note.as_deref(), Some(want));
    // The folder it lies in, too, and it is not any packed file that is named.
    let advice = |dir: &Path| {
        crate::check_install(dir).findings[0]
            .advice
            .clone()
            .unwrap()
    };
    assert_eq!(advice(tmp.path()), want);
    fs::remove_file(&zip).unwrap();
    assert!(advice(tmp.path()).contains("install it first"));
    // Beside the unpacked game it is one of the files there.
    game(tmp.path());
    let kept = correct_pick(&tmp.path().join("holiday.zip"));
    assert_eq!(kept.dir, tmp.path());
    assert!(kept.note.unwrap().contains("its folder is used"));
}
