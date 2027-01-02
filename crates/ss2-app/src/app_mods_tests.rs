use std::path::Path;

use ss2_testkit::fixtures::ZipBuilder;

use super::*;

fn gro(dir: &Path, name: &str, files: &[(&str, &str)]) {
    std::fs::create_dir_all(dir).unwrap();
    let mut zip = ZipBuilder::new();
    for (path, data) in files {
        zip = zip.add(*path, data.as_bytes().to_vec());
    }
    std::fs::write(dir.join(name), zip.finish().unwrap()).unwrap();
}

/// A small install: the base game, `Alpha` (data only), `Beta` (needs Alpha, own program code) and `Gamma` (data only, needs
/// the mod `Missing`).
fn install() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    gro(root, "All_PC_01.gro", &[("Content/x.txt", "base")]);
    gro(
        root,
        "Patch_02_068.gro",
        &[
            ("Content/SeriousSam2.mod", "MODULES = Sam2Game ;"),
            ("Content/SeriousSam2.nfo", "NAME = \"Serious Sam 2\" ;"),
        ],
    );
    let content = root.join("Content");
    std::fs::create_dir_all(&content).unwrap();
    let write = |name: &str, text: &str| std::fs::write(content.join(name), text).unwrap();
    write("Alpha.mod", "MODULES = Sam2Game <TOOLS>Sam2GameGui ;");
    write(
        "Alpha.nfo",
        "NAME = \"Alpha Mod\" ;\nAUTHOR = \"A. Author\" ;",
    );
    gro(
        &content.join("Alpha"),
        "Alpha.gro",
        &[("Content/x.txt", "alpha")],
    );
    write("Beta.mod", "MODULES = BetaGame ;");
    write("Beta.nfo", "NAME = \"Beta\" ;\nREQUIRES_MOD = \"Alpha\" ;");
    gro(
        &content.join("Beta"),
        "Beta.gro",
        &[("Content/x.txt", "beta")],
    );
    write("Gamma.mod", "MODULES = Sam2Game ;");
    write(
        "Gamma.nfo",
        "NAME = \"Gamma\" ;\nREQUIRES_MOD = \"Missing\" ;",
    );
    gro(
        &content.join("Gamma"),
        "Gamma.gro",
        &[("Content/x.txt", "gamma")],
    );
    dir
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

#[test]
fn wrapping_breaks_at_spaces_and_cuts_a_long_word() {
    assert_eq!(wrap("one two three", 7), ["one two", "three"]);
    assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
    assert_eq!(wrap("   ", 4), Vec::<String>::new());
    assert!(
        wrap("a b c d e f g h i j k l m n o p q r s t u v w x y z", 9)
            .iter()
            .all(|l| l.chars().count() <= 9)
    );
}

#[test]
fn the_page_lists_the_mods_with_on_off_and_what_cannot_run() {
    let dir = install();
    let installed = ss2_vfs::scan_installed_mods(dir.path()).unwrap();
    let rows = entries(&installed, &names(&["alpha"]), &[], &StringTable::new());
    let by = |id: &str| rows.iter().find(|r| r.file == id).unwrap();
    assert_eq!(rows.len(), 3, "the base game is not a row");
    assert_eq!(rows[0].name, "Alpha Mod", "on first");
    assert_eq!(
        (by("alpha").age.as_str(), by("alpha").level.as_str()),
        ("ON", "On: starts when you leave")
    );
    assert!(by("alpha").details[0].starts_with("By A. Author"));
    assert!(by("alpha").details.iter().any(|l| l.contains("Data only")));
    // Program code of its own: cannot be turned on, and the page says why.
    assert_eq!(by("beta").age, "NOT RUN");
    assert!(by("beta").details.iter().any(|l| l.contains("BetaGame")));
    // A requirement that is not installed.
    assert_eq!(by("gamma").age, "NOT RUN");
    assert!(by("gamma").details.join(" ").contains("missing"));
    // Off and running: it stops with the next start.
    let rows = entries(&installed, &[], &names(&["alpha"]), &StringTable::new());
    let alpha = rows.iter().find(|r| r.file == "alpha").unwrap();
    assert_eq!(
        (alpha.age.as_str(), alpha.level.as_str()),
        ("OFF", "Off: stops when you leave")
    );
    let rows = entries(
        &installed,
        &names(&["alpha"]),
        &names(&["alpha"]),
        &StringTable::new(),
    );
    assert_eq!(rows[0].level, "On: running now");
}

#[test]
fn every_detail_line_fits_the_column() {
    let dir = install();
    let installed = ss2_vfs::scan_installed_mods(dir.path()).unwrap();
    for row in entries(
        &installed,
        &names(&["alpha", "gamma"]),
        &[],
        &StringTable::new(),
    ) {
        for line in &row.details {
            assert!(line.chars().count() <= DETAIL_COLUMNS, "{line}");
        }
        assert!(row.details.len() <= ss2_ui::menu_skin::mods::DETAIL_LINES);
    }
}

#[test]
fn a_change_waits_for_the_page_to_be_left_unless_the_command_line_chose() {
    assert_eq!(pending_note(&[], &[], false), None);
    assert_eq!(pending_note(&names(&["a"]), &names(&["a"]), false), None);
    let note = pending_note(&names(&["a"]), &[], false).unwrap();
    assert!(note.contains("leave this page"));
    let note = pending_note(&[], &names(&["a"]), true).unwrap();
    assert!(note.contains("--mod"));
}

/// The install with two more data-only mods: `Delta` (needs Alpha) and `Echo`.
fn more_mods() -> tempfile::TempDir {
    let dir = install();
    let content = dir.path().join("Content");
    for (id, nfo) in [
        ("Delta", "NAME = \"Delta\" ;\nREQUIRES_MOD = \"Alpha\" ;"),
        (
            "Echo",
            "NAME = \"Echo\" ;\nTHUMBNAIL = \"Content/Echo/t.tex\" ;",
        ),
    ] {
        std::fs::write(content.join(format!("{id}.mod")), "MODULES = Sam2Game ;").unwrap();
        std::fs::write(content.join(format!("{id}.nfo")), nfo).unwrap();
        gro(
            &content.join(id),
            &format!("{id}.gro"),
            &[("Content/x.txt", id), ("Content/Echo/t.tex", "picture")],
        );
    }
    dir
}

#[test]
fn a_mod_is_moved_in_the_load_order_unless_a_requirement_holds_it() {
    let dir = more_mods();
    let installed = ss2_vfs::scan_installed_mods(dir.path()).unwrap();
    let on = names(&["delta", "echo"]);
    // Alpha is pulled in before Delta, and the rows follow the order.
    assert_eq!(load_order(&installed, &on), ["alpha", "delta", "echo"]);
    let rows = entries(&installed, &on, &[], &StringTable::new());
    let ids: Vec<&str> = rows.iter().map(|r| r.file.as_str()).collect();
    assert_eq!(ids, ["alpha", "delta", "echo", "beta", "gamma"]);
    assert_eq!(rows[0].age, "ON");
    assert!(rows[2].details.iter().any(|l| l.contains("Loaded 3 of 3")));
    // Only a mod with a picture asks for one.
    assert_eq!(
        (rows[2].level_id.as_str(), rows[0].level_id.as_str()),
        ("echo", "")
    );
    let next = moved(&installed, &on, "echo", false).unwrap().unwrap();
    assert_eq!(load_order(&installed, &next), ["alpha", "echo", "delta"]);
    assert_eq!(
        moved(&installed, &on, "delta", false),
        None,
        "first of the chosen"
    );
    assert_eq!(moved(&installed, &on, "echo", true), None, "last");
    let both = names(&["alpha", "delta"]);
    assert_eq!(moved(&installed, &both, "delta", false), Some(Err(())));
}

#[test]
fn a_mods_picture_is_read_from_its_own_archive_without_mounting_it() {
    let dir = more_mods();
    let installed = ss2_vfs::scan_installed_mods(dir.path()).unwrap();
    let read = |id| ss2_vfs::read_mod_thumbnail(dir.path(), &installed, id);
    assert_eq!(read("echo").as_deref(), Some(b"picture".as_slice()));
    assert_eq!(read("delta"), None, "names no picture");
}

/// An app on the made-up install, its choice kept in a folder of its own.
fn app_on(dir: &Path, config: &Path) -> App {
    let mut app = crate::app::tests::app();
    let choice = ModChoiceInput::new(None, None);
    let game = GameData::open_with_mods(dir, &choice).unwrap();
    app.levels = std::sync::Arc::new(Levels::new(Some(game)));
    let store = crate::mod_choice::store_path(config);
    app.mods_page.set_stores((Some(store.clone()), Some(store)));
    app
}

#[test]
fn leaving_the_page_mounts_the_chosen_mods_without_a_restart() {
    let (dir, config) = (install(), tempfile::tempdir().unwrap());
    let mut app = app_on(dir.path(), config.path());
    let running = |app: &App| app.levels.mods().unwrap().ids();
    let file = |app: &App| {
        let path = ss2_vfs::VfsPath::new("Content/x.txt").unwrap();
        app.levels.vfs().unwrap().read(&path).unwrap()
    };
    app.open_mods();
    app.toggle_mod("alpha");
    assert!(running(&app).is_empty(), "not before the page is left");
    app.leave_mods();
    assert!(app.slots.is_none());
    assert_eq!(running(&app), ["alpha"]);
    assert_eq!(file(&app), b"alpha");
    // And off again: the plain game, though the install could select a mod of its own.
    app.open_mods();
    app.toggle_mod("alpha");
    app.leave_mods();
    assert!(running(&app).is_empty());
    assert_eq!(file(&app), b"base");
}

#[test]
fn the_page_says_which_files_two_mods_share_and_whose_copy_is_seen() {
    let (dir, config) = (more_mods(), tempfile::tempdir().unwrap());
    let mut app = app_on(dir.path(), config.path());
    let says = |app: &App, id: &str| {
        let open = app.mods_page.open.as_ref().unwrap();
        let mut rows = entries(
            &open.installed,
            &open.enabled,
            &open.running,
            &StringTable::new(),
        );
        let order = load_order(&open.installed, &open.enabled);
        add_conflicts(
            &mut rows,
            dir.path(),
            &open.installed,
            &order,
            &StringTable::new(),
        );
        let row = rows.into_iter().find(|r| r.file == id).unwrap();
        row.details.join(" ")
    };
    app.open_mods();
    app.toggle_mod("alpha");
    assert!(!says(&app, "alpha").contains("other mods"), "one mod");
    app.toggle_mod("echo");
    assert!(says(&app, "alpha").contains("0 won, 1 lost"));
    assert!(says(&app, "echo").contains("1 won, 0 lost"));
    // Alpha is needed by Delta: turning it on or off changes nothing and is said.
    app.toggle_mod("alpha");
    app.toggle_mod("delta");
    app.toggle_mod("alpha");
    assert!(app.mods_page.open.as_ref().unwrap().enabled == ["echo", "delta"]);
}

/// T13-045: the original keeps the settings and the profiles of a mod in the mod's own folder, so those count while it runs.
#[test]
fn a_mod_that_runs_has_its_own_settings_and_profiles() {
    use crate::level_session::{OPTIONS_FILE, bloom_bias, particle_bias};
    let (dir, config) = (more_mods(), tempfile::tempdir().unwrap());
    let put = |path: &str, text: &str| {
        let file = dir.path().join("Content").join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    let base =
        "efx_fParticleBias = 1.25;\r\nefx_fBloomBias = 0.8;\r\nstr_strCurrentLocale = \"rus\";\r\n";
    put("SeriousSam2/Sam2.ini", base);
    put("SeriousSam2/PlayerProfiles/1/Profile.txt", "A");
    let own = "efx_fParticleBias = 2;\r\nstr_strCurrentLocale = \"\";\r\n";
    put("Echo/ECHO.ini", own);
    put("Echo/PlayerProfiles/2/Profile.txt", "B");
    let seen = |on: &[&str]| {
        let store = crate::mod_choice::store_path(config.path());
        crate::mod_choice::save_choice(&store, &names(on)).unwrap();
        let game = GameData::open_with_mods(dir.path(), &ModChoiceInput::new(None, Some(&store)));
        let game = game.unwrap();
        assert_eq!(game.mods().ids(), on);
        let profiles = ["1", "2"].map(|folder| {
            let path = format!("Content/SeriousSam2/PlayerProfiles/{folder}/Profile.txt");
            game.vfs().exists(&ss2_vfs::VfsPath::new(&path).unwrap())
        });
        let locale = crate::strings::current_locale(game.vfs());
        (particle_bias(game.vfs()), profiles, locale)
    };
    let plain = (1.25, [true, false], "rus".to_owned());
    // The language of an edition stays where the mod's settings name none.
    let echo = (2.0, [false, true], "rus".to_owned());
    assert_eq!(seen(&["echo"]), echo);
    assert_eq!(seen(&["alpha"]), plain, "a mod without settings");
    assert_eq!(seen(&["echo", "alpha"]), echo);
    // A setting that the mod's file leaves out is the engine's own, not the base game's.
    let store = crate::mod_choice::store_path(config.path());
    crate::mod_choice::save_choice(&store, &names(&["echo"])).unwrap();
    let choice = ModChoiceInput::new(None, Some(&store));
    let game = GameData::open_with_mods(dir.path(), &choice).unwrap();
    assert_eq!(bloom_bias(game.vfs()), ss2_render::DEFAULT_BLOOM_BIAS);
    put("Echo/ECHO.ini", "str_strCurrentLocale = \"deu\";");
    let game = GameData::open_with_mods(dir.path(), &choice).unwrap();
    assert_eq!(crate::strings::current_locale(game.vfs()), "deu");
    assert!(
        game.vfs()
            .exists(&ss2_vfs::VfsPath::new(OPTIONS_FILE).unwrap())
    );
}

/// T13-041: a choice file that cannot be read is told with the other notices of the start (the HUD says them), and the file stays.
#[test]
fn a_damaged_choice_file_is_among_the_notices_of_the_start() {
    let (dir, config) = (install(), tempfile::tempdir().unwrap());
    let store = crate::mod_choice::store_path(config.path());
    std::fs::write(&store, "enabled = [").unwrap();
    let choice = ModChoiceInput::new(None, Some(&store));
    let game = GameData::open_with_mods(dir.path(), &choice).unwrap();
    let notices = &game.mods().notices;
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("mods.toml"), "{notices:?}");
    assert!(game.mods().ids().is_empty());
    assert_eq!(std::fs::read_to_string(&store).unwrap(), "enabled = [");
}

/// T13-041: of the mods the player chose, one that is gone from the disk is told and the others run, as the page shows them.
#[test]
fn a_saved_mod_that_is_gone_does_not_switch_the_others_off() {
    let (dir, config) = (more_mods(), tempfile::tempdir().unwrap());
    let store = crate::mod_choice::store_path(config.path());
    crate::mod_choice::save_choice(&store, &names(&["alpha", "removed", "echo"])).unwrap();
    let choice = ModChoiceInput::new(None, Some(&store));
    let game = GameData::open_with_mods(dir.path(), &choice).unwrap();
    assert_eq!(game.mods().ids(), ["alpha", "echo"]);
    assert_eq!(game.mods().notices.len(), 1, "{:?}", game.mods().notices);
    assert!(game.mods().notices[0].contains("removed"));
    let mut app = crate::app::tests::app();
    app.levels = std::sync::Arc::new(Levels::new(Some(game)));
    app.mods_page.set_stores((Some(store.clone()), Some(store)));
    app.open_mods();
    let open = app.mods_page.open.as_ref().unwrap();
    // What the page shows as on is what runs: no "the mods change when you leave" for a choice that is already in force.
    assert_eq!(open.enabled, ["alpha", "echo"]);
    assert_eq!(open.running, ["alpha", "echo"]);
}

/// T13-042: the install of `install()` whose patches also describe a mod that is not in the folder (`Patchonly`: only a descriptor).
fn patched() -> tempfile::TempDir {
    let dir = install();
    gro(
        dir.path(),
        "Patch_02_070.gro",
        &[
            ("Content/Patchonly.mod", "MODULES = Sam2Game ;"),
            ("Content/Patchonly.nfo", "NAME = \"Patch Only\" ;"),
        ],
    );
    dir
}

/// T13-042: a mod that only the game's patches describe is no row of the page, cannot be turned on, and a choice that holds it
/// (0.1.3 let it be switched on) starts the other mods without a word and without the ghost among the mods co-op compares.
#[test]
fn a_mod_that_only_the_patches_describe_is_not_offered() {
    let (dir, config) = (patched(), tempfile::tempdir().unwrap());
    let store = crate::mod_choice::store_path(config.path());
    crate::mod_choice::save_choice(&store, &names(&["patchonly", "alpha"])).unwrap();
    let choice = ModChoiceInput::new(None, Some(&store));
    let game = GameData::open_with_mods(dir.path(), &choice).unwrap();
    assert_eq!(game.mods().ids(), ["alpha"]);
    assert!(game.mods().notices.is_empty(), "{:?}", game.mods().notices);
    let mut app = crate::app::tests::app();
    app.levels = std::sync::Arc::new(Levels::new(Some(game)));
    app.mods_page.set_stores((Some(store.clone()), Some(store)));
    app.open_mods();
    let open = app.mods_page.open.as_ref().unwrap();
    assert_eq!(open.enabled, ["alpha"]);
    assert_eq!(open.running, ["alpha"]);
    assert!(open.installed.get("patchonly").is_none());
    let rows = entries(
        &open.installed,
        &open.enabled,
        &open.running,
        &StringTable::new(),
    );
    assert!(rows.iter().all(|r| r.file != "patchonly"), "{rows:?}");
    // Asked for anyway, nothing is turned on.
    app.toggle_mod("patchonly");
    assert_eq!(app.mods_page.open.as_ref().unwrap().enabled, ["alpha"]);
}

/// T13-042: on an install with only the patches' mods the page has no row at all, which is when it says how a mod gets in.
#[test]
fn a_patched_install_with_no_mod_of_its_own_has_an_empty_page() {
    let dir = tempfile::tempdir().unwrap();
    gro(dir.path(), "All_PC_01.gro", &[("Content/x.txt", "base")]);
    gro(
        dir.path(),
        "Patch_02_068.gro",
        &[
            ("Content/SeriousSam2.mod", "MODULES = Sam2Game ;"),
            ("Content/Patchonly.mod", "MODULES = Sam2Game ;"),
            ("Content/Patchonly.nfo", "NAME = \"Patch Only\" ;"),
        ],
    );
    let installed = ss2_vfs::scan_installed_mods(dir.path()).unwrap();
    assert!(entries(&installed, &[], &[], &StringTable::new()).is_empty());
}

/// T13-042: a save that 0.1.3 stamped with such a mod is the same game as one stamped without it.
#[test]
fn a_save_stamped_with_a_mod_that_has_no_files_is_not_another_set_of_mods() {
    let (dir, config) = (patched(), tempfile::tempdir().unwrap());
    let app = app_on(dir.path(), config.path());
    assert_eq!(
        app.saved_mods_that_count(&names(&["patchonly", "alpha"])),
        ["alpha"]
    );
    assert_eq!(
        app.saved_mods_that_count(&names(&["removed", "alpha"])),
        ["removed", "alpha"],
        "a mod that is gone is still another set"
    );
}

#[test]
fn a_folder_opened_by_the_wizard_gets_the_saved_mods() {
    let (dir, config) = (install(), tempfile::tempdir().unwrap());
    let store = crate::mod_choice::store_path(config.path());
    crate::mod_choice::save_choice(&store, &names(&["alpha"])).unwrap();
    let mut app = app_on(dir.path(), config.path());
    // As the wizard does: the folder opened without mods.
    app.levels = std::sync::Arc::new(Levels::new(Some(GameData::open(dir.path()).unwrap())));
    app.mods_of_new_folder();
    assert_eq!(app.levels.mods().unwrap().ids(), ["alpha"]);
}

/// T13-043: a mod that needs a mod that needs one that is not there cannot be turned on either.
#[test]
fn what_a_needed_mod_needs_counts_too() {
    let dir = install();
    let content = dir.path().join("Content");
    let write = |name: &str, text: &str| std::fs::write(content.join(name), text).unwrap();
    for (id, needs) in [("Delta", "Gamma"), ("Ring1", "Ring2"), ("Ring2", "Ring1")] {
        write(&format!("{id}.mod"), "MODULES = Sam2Game ;");
        write(
            &format!("{id}.nfo"),
            &format!("NAME = \"{id}\" ;\nREQUIRES_MOD = \"{needs}\" ;"),
        );
        gro(
            &content.join(id),
            &format!("{id}.gro"),
            &[("Content/y.txt", "y")],
        );
    }
    let installed = ss2_vfs::scan_installed_mods(dir.path()).unwrap();
    let why = |id: &str| cannot_run(&installed, installed.get(id).unwrap());
    assert_eq!(
        why("delta").as_deref(),
        Some("it needs the mod missing, which is not installed")
    );
    assert!(why("ring1").unwrap().contains("circle"));
    assert_eq!(why("alpha"), None);
}

/// T13-043: what somebody put there and cannot be loaded has a row with the reason, in the player's language too.
#[test]
fn a_mod_that_is_put_in_wrong_is_listed_with_the_reason() {
    let dir = install();
    let content = dir.path().join("Content");
    let some = [("Content/y.txt", "y")];
    // No .mod file; one that is no mod file; one folder too deep.
    gro(&content.join("Orphan"), "a.gro", &some);
    std::fs::write(content.join("Broken.mod"), "MODULES = {").unwrap();
    gro(&content.join("Broken"), "a.gro", &some);
    std::fs::write(content.join("Deep.mod"), "MODULES = Sam2Game ;").unwrap();
    gro(&content.join("Deep").join("Deep"), "a.gro", &some);
    let installed = ss2_vfs::scan_installed_mods(dir.path()).unwrap();
    for (strings, reasons) in [
        (
            StringTable::new(),
            [
                "no file orphan.mod",
                "cannot be read",
                "directly in its folder",
            ],
        ),
        (
            ss2_ui::l10n::own_table("rus"),
            ["нет файла orphan.mod", "не читается", "прямо в его папке"],
        ),
    ] {
        let rows = entries(&installed, &[], &[], &strings);
        assert_eq!(rows.len(), 6);
        for (id, reason) in ["orphan", "broken", "deep"].into_iter().zip(reasons) {
            let row = rows.iter().find(|r| r.file == id).unwrap();
            assert_eq!(row.age, "NOT RUN");
            let told = row.details.join(" ");
            assert!(told.contains(reason), "{told}");
        }
    }
}

/// T13-043: a level description that a mod broke does not take the game away.
#[test]
fn a_mod_with_a_damaged_level_description_starts() {
    let dir = install();
    let levels = "Content/SeriousSam2/Levels/g";
    gro(
        &dir.path().join("Content/Alpha"),
        "Alpha.gro",
        &[
            (&format!("{levels}/bad/bad.nfo"), "NAME \"no equals sign"),
            (&format!("{levels}/bad/bad.wld"), "w"),
        ],
    );
    let config = tempfile::tempdir().unwrap();
    let store = crate::mod_choice::store_path(config.path());
    crate::mod_choice::save_choice(&store, &names(&["alpha"])).unwrap();
    let game =
        GameData::open_with_mods(dir.path(), &ModChoiceInput::new(None, Some(&store))).unwrap();
    assert_eq!(game.mods().ids(), ["alpha"]);
}
