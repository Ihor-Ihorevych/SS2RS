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
    let rows = entries(&installed, &names(&["alpha"]), &[]);
    let by = |id: &str| rows.iter().find(|r| r.file == id).unwrap();
    assert_eq!(rows.len(), 3, "the base game is not a row");
    assert_eq!(rows[0].name, "Alpha Mod", "sorted by name");
    assert_eq!(
        (by("alpha").age.as_str(), by("alpha").level.as_str()),
        ("ON", "On: starts with the next start")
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
    let rows = entries(&installed, &[], &names(&["alpha"]));
    let alpha = rows.iter().find(|r| r.file == "alpha").unwrap();
    assert_eq!(
        (alpha.age.as_str(), alpha.level.as_str()),
        ("OFF", "Off: stops with the next start")
    );
    let rows = entries(&installed, &names(&["alpha"]), &names(&["alpha"]));
    assert_eq!(rows[0].level, "On: running now");
}

#[test]
fn every_detail_line_fits_the_column() {
    let dir = install();
    let installed = ss2_vfs::scan_installed_mods(dir.path()).unwrap();
    for row in entries(&installed, &names(&["alpha", "gamma"]), &[]) {
        for line in &row.details {
            assert!(line.chars().count() <= DETAIL_COLUMNS, "{line}");
        }
        assert!(row.details.len() <= ss2_ui::menu_skin::mods::DETAIL_LINES);
    }
}

#[test]
fn a_restart_is_asked_for_only_when_the_choice_differs_from_the_run() {
    assert_eq!(restart_note(&[], &[]), None);
    assert_eq!(restart_note(&names(&["a"]), &names(&["a"])), None);
    assert!(restart_note(&names(&["a"]), &[]).is_some());
    assert!(restart_note(&[], &names(&["a"])).is_some());
}
