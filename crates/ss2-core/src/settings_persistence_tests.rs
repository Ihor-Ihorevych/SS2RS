use crate::settings::{Settings, default_path};
use std::fs;
use std::path::{Path, PathBuf};

fn in_dir(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("settings.toml")
}

#[test]
fn roundtrip_preserves_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = in_dir(&dir);
    let s = Settings {
        vsync: false,
        fullscreen: true,
        master_volume: 0.35,
        music_volume: 0.1,
        sfx_volume: 0.9,
        sky_fog: true,
        difficulty: "easy".to_owned(),
        combo_weapons: true,
        vertical_weapons_list: true,
    };
    s.save_to(&path).unwrap();
    assert_eq!(Settings::load_from(&path), s);
}

#[test]
fn missing_file_gives_defaults() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(Settings::load_from(&in_dir(&dir)), Settings::default());
}

#[test]
fn corrupt_file_gives_defaults() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(in_dir(&dir), "not toml {{{").unwrap();
    assert_eq!(Settings::load_from(&in_dir(&dir)), Settings::default());
}

#[test]
fn wrong_type_gives_defaults() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(in_dir(&dir), "vsync = \"yes\"\n").unwrap();
    assert_eq!(Settings::load_from(&in_dir(&dir)), Settings::default());
}

#[test]
fn empty_file_gives_defaults() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(in_dir(&dir), "").unwrap();
    assert_eq!(Settings::load_from(&in_dir(&dir)), Settings::default());
}

#[test]
fn partial_file_fills_missing_fields() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(in_dir(&dir), "vsync = false\n").unwrap();
    let s = Settings::load_from(&in_dir(&dir));
    assert!(!s.vsync);
    assert_eq!(s.master_volume, Settings::default().master_volume);
}

#[test]
fn unknown_fields_are_ignored() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(in_dir(&dir), "banana = 3\nvsync = false\n").unwrap();
    assert!(!Settings::load_from(&in_dir(&dir)).vsync);
}

#[test]
fn out_of_range_volume_is_clamped() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(in_dir(&dir), "master_volume = 7.0\nmusic_volume = -1.0\n").unwrap();
    let s = Settings::load_from(&in_dir(&dir));
    assert_eq!(s.master_volume, 1.0);
    assert_eq!(s.music_volume, 0.0);
}

#[test]
fn nan_volume_falls_back_to_default() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(in_dir(&dir), "music_volume = nan\n").unwrap();
    assert_eq!(Settings::load_from(&in_dir(&dir)).music_volume, 0.6);
}

#[test]
fn save_creates_missing_parent_dirs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a").join("b").join("settings.toml");
    Settings::default().save_to(&path).unwrap();
    assert!(path.is_file());
}

#[test]
fn save_leaves_no_tmp_file() {
    let dir = tempfile::tempdir().unwrap();
    Settings::default().save_to(&in_dir(&dir)).unwrap();
    Settings::default().save_to(&in_dir(&dir)).unwrap(); // overwrite path too
    let names: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["settings.toml".to_string()]);
}

#[test]
fn save_to_unwritable_path_returns_error_not_panic() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("blocker");
    fs::write(&blocker, "i am a file").unwrap();
    let result = Settings::default().save_to(&blocker.join("settings.toml"));
    assert!(result.is_err());
}

#[test]
fn default_path_is_under_an_ss2rs_folder() {
    if let Some(p) = default_path() {
        assert!(
            p.ends_with(Path::new("SS2RS").join("settings.toml")),
            "{p:?}"
        );
    }
}

/// T10-169: a settings file the player saved with another editor (UTF-16, or UTF-8 with a mark) is read, not thrown away for defaults.
#[test]
fn a_file_saved_by_another_editor_is_read() {
    let text = "version = 1\r\nsky_fog = true\r\ndifficulty = \"easy\"\r\n";
    let dir = tempfile::tempdir().unwrap();
    let mut utf16 = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        utf16.extend(unit.to_le_bytes());
    }
    let mut marked = vec![0xEF, 0xBB, 0xBF];
    marked.extend(text.as_bytes());
    for (name, bytes) in [("utf16", utf16), ("marked", marked)] {
        let path = dir.path().join(format!("{name}.toml"));
        fs::write(&path, bytes).unwrap();
        let loaded = Settings::load_from(&path);
        assert!(loaded.sky_fog, "{name}");
        assert_eq!(loaded.difficulty, "easy", "{name}");
    }
}
