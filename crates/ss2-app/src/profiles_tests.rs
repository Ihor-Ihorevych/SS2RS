use super::*;

fn store(root: &Path) -> ProfileStore {
    ProfileStore::open(&root.join("config"), &root.join("saves"))
}

#[test]
fn without_an_index_there_is_one_profile_on_the_files_the_game_always_used() {
    let tmp = tempfile::tempdir().unwrap();
    let store = store(tmp.path());
    assert_eq!(store.names(), [FIRST_NAME]);
    assert_eq!(store.active(), 0);
    let paths = store.paths(0);
    assert_eq!(paths.settings, tmp.path().join("config/settings.toml"));
    assert_eq!(paths.saves, tmp.path().join("saves"));
    // Looking at the profiles writes nothing.
    assert!(!tmp.path().join("config").exists());
}

#[test]
fn a_new_profile_has_folders_of_its_own_and_survives_a_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let mut a = store(tmp.path());
    assert_eq!(a.create("  Groovy Gregory "), Ok(1));
    let paths = a.paths(1);
    assert_eq!(
        paths.settings,
        tmp.path()
            .join("config/profiles/p2-groovy-gregory/settings.toml")
    );
    assert_eq!(
        paths.saves,
        tmp.path().join("saves/profiles/p2-groovy-gregory")
    );
    assert!(paths.saves.is_dir() && paths.settings.parent().unwrap().is_dir());
    a.set_active(1);
    let b = store(tmp.path());
    assert_eq!(b.names(), [FIRST_NAME, "Groovy Gregory"]);
    assert_eq!(b.active(), 1);
    assert_eq!(b.paths(1), paths);
}

#[test]
fn names_are_checked_and_a_rename_keeps_the_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = store(tmp.path());
    assert_eq!(s.create(""), Err(ProfileProblem::TooShort));
    assert_eq!(s.create("serious SAM"), Err(ProfileProblem::Duplicate));
    s.create("Mia").unwrap();
    let before = s.paths(1);
    assert_eq!(s.rename(1, "Maya"), Ok(()));
    assert_eq!(s.names(), [FIRST_NAME, "Maya"]);
    assert_eq!(s.paths(1), before);
    assert_eq!(s.rename(1, "serious sam"), Err(ProfileProblem::Duplicate));
    // The first profile can be renamed too.
    assert_eq!(s.rename(0, "Sam"), Ok(()));
    assert_eq!(store(tmp.path()).names(), ["Sam", "Maya"]);
}

#[test]
fn deleting_takes_the_profiles_folders_but_never_the_first_profiles_files() {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = store(tmp.path());
    std::fs::create_dir_all(tmp.path().join("saves")).unwrap();
    let old_save = tmp.path().join("saves/quicksave.ss2save");
    std::fs::write(&old_save, b"mine").unwrap();
    s.create("Mia").unwrap();
    s.create("Pete").unwrap();
    s.set_active(2);
    let mia = s.paths(1);
    std::fs::write(mia.saves.join("a.ss2save"), b"x").unwrap();
    assert_eq!(s.delete(0), Err(ProfileProblem::Kept));
    assert_eq!(s.delete(1), Ok(()));
    assert!(!mia.saves.exists() && !mia.settings.parent().unwrap().exists());
    assert_eq!(s.names(), [FIRST_NAME, "Pete"]);
    assert_eq!(s.active(), 1, "the profile in use is still Pete");
    assert_eq!(s.delete(1), Ok(()));
    assert_eq!(
        s.active(),
        0,
        "the profile in use went, the first one is used"
    );
    assert_eq!(std::fs::read(&old_save).unwrap(), b"mine");
}

#[test]
fn the_list_is_full_at_the_most_profiles() {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = store(tmp.path());
    for i in 1..MAX_PROFILES {
        s.create(&format!("P{i}")).unwrap();
    }
    assert_eq!(s.create("One more"), Err(ProfileProblem::TooMany));
    assert_eq!(s.names().len(), MAX_PROFILES);
}

#[test]
fn a_damaged_index_is_read_as_far_as_it_makes_sense() {
    let tmp = tempfile::tempdir().unwrap();
    let config = tmp.path().join("config");
    std::fs::create_dir_all(&config).unwrap();
    let index = config.join(INDEX_FILE);
    std::fs::write(&index, "this is { not toml").unwrap();
    assert_eq!(store(tmp.path()).names(), [FIRST_NAME]);
    // A folder that tries to leave the profiles folder, a repeat and a nameless entry are left out; the first
    // profile is put in when the file does not list it; an active index out of range is the first.
    std::fs::write(
        &index,
        r#"
active = 9
[[profile]]
name = "Evil"
folder = "../../x"
[[profile]]
name = "Mia"
folder = "p2-mia"
[[profile]]
name = "mia"
folder = "p3-mia"
[[profile]]
name = ""
folder = "p4"
"#,
    )
    .unwrap();
    let s = store(tmp.path());
    assert_eq!(s.names(), [FIRST_NAME, "Mia"]);
    assert_eq!(s.active(), 0);
}

/// T10-198: an index that a power cut emptied, or an editor broke, costs nobody their profile: the one before it is read, and a profile
/// that this one does not know either is found by its folder.
#[test]
fn a_lost_index_loses_no_profile() {
    for broken in ["", "this is { not toml", "active = 1\n"] {
        let tmp = tempfile::tempdir().unwrap();
        let mut s = store(tmp.path());
        s.create("Міла").unwrap();
        let mia = s.create("Mia B").unwrap();
        s.set_active(mia);
        let bob = s.create("Bob").unwrap();
        let paths: Vec<_> = (0..4).map(|i| s.paths(i)).collect();
        assert_eq!(bob, 3);
        std::fs::write(tmp.path().join("config").join(INDEX_FILE), broken).unwrap();
        // What is no profile's folder is none.
        std::fs::create_dir_all(tmp.path().join("config/profiles/Neuer Ordner")).unwrap();
        std::fs::write(tmp.path().join("config/profiles/p9-file"), "").unwrap();

        let mut s = store(tmp.path());
        assert_eq!(
            s.names(),
            [FIRST_NAME, "Міла", "Mia B", "Bob"],
            "{broken:?}"
        );
        assert_eq!(s.active(), mia, "{broken:?}");
        assert_eq!((0..4).map(|i| s.paths(i)).collect::<Vec<_>>(), paths);
        // The next write keeps them all, and so does a start after it.
        s.create("Eve").unwrap();
        let s = store(tmp.path());
        assert_eq!(s.names(), [FIRST_NAME, "Міла", "Mia B", "Bob", "Eve"]);
    }
}

/// T10-198: with both files gone bad the folders are all there is, and a name that is not in one is made.
#[test]
fn profiles_are_found_by_their_folders() {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = store(tmp.path());
    for name in ["Міла", "Mia B", "Bob"] {
        s.create(name).unwrap();
    }
    let config = tmp.path().join("config");
    std::fs::write(config.join(INDEX_FILE), "").unwrap();
    std::fs::write(config.join("profiles.toml.bak"), "").unwrap();
    let s = store(tmp.path());
    assert_eq!(s.names(), [FIRST_NAME, "Profile 2", "mia b", "bob"]);
    assert_eq!(s.active(), 0);
    // A list that was read is believed: a folder left by a delete that could not finish is no profile.
    std::fs::write(
        config.join(INDEX_FILE),
        "[[profile]]\nname = \"Ann\"\nfolder = \"\"\n",
    )
    .unwrap();
    assert_eq!(store(tmp.path()).names(), ["Ann"]);
}

#[test]
fn folder_names_come_from_the_name_without_surprises() {
    assert_eq!(slug("Fast Finger Freddy"), "fast-finger-freddy");
    assert_eq!(slug("  --A..B--  "), "a-b");
    assert_eq!(slug("Ünï"), "n");
    assert_eq!(slug("CON"), "con");
    assert!(safe_folder("p2-con") && !safe_folder("a/b") && !safe_folder(".."));
}
