//! A re-import over an older copy (T03-150) on fake trees, and on real folders for the links.

use super::*;
use crate::copy::{SPACE_MARGIN, copy_all};
use crate::error::ImportError;
use crate::fake::{FakeDest, FakeSource};
use crate::plan::plan;
use crate::progress::{Cancel, Progress};

const DATA_MOD: &str = "MODULES = Sam2Game ;";
const NATIVE_MOD: &str = "MODULES = InSamnity2Game ;";

/// The first edition: a patch, a Russian language folder with a file the next edition has not, and two mods.
fn old_source() -> FakeSource {
    let mut s = FakeSource::new("Serious Sam 2");
    s.file("All_PC_01.gro", 3_000);
    s.file("All_PC_02.gro", 2_000);
    s.file("Movies_PC_01.gro", 1_000);
    s.file("Patch_02_068.gro", 50);
    s.file("Content/SeriousSam2/Locales/rus/Game.tbl", 40);
    s.file("Content/SeriousSam2/Locales/rus/Old.tbl", 41);
    s.file(
        "Content/SeriousSam2/Locales/rus/Content/SeriousSam2/Sounds/old.wav",
        42,
    );
    s.text_file("Content/Gone.mod", DATA_MOD);
    s.text_file("Content/Gone.nfo", "NAME = \"Gone\" ;");
    s.file("Content/Gone/Gone.gro", 700);
    s.file("Content/Gone/ReplaceHistory.txt", 9);
    s.text_file("Content/Kept.mod", DATA_MOD);
    s.file("Content/Kept/Kept.gro", 600);
    s.file("Content/Kept/old_update.gro", 100);
    s
}

/// The next edition: the newer patch, the same language file and a mod that has lost its old update and gained a new one; no `Gone`.
fn new_source() -> FakeSource {
    let mut s = FakeSource::new("Serious Sam 2");
    s.file("All_PC_01.gro", 3_000);
    s.file("All_PC_02.gro", 2_000);
    s.file("Movies_PC_01.gro", 1_000);
    s.file("Patch_02_100_800000.gro", 60);
    s.file("Content/SeriousSam2/Locales/rus/Game.tbl", 40);
    s.file("Content/SeriousSam2/Levels/a/a.wld", 11);
    s.text_file("Content/Kept.mod", DATA_MOD);
    s.file("Content/Kept/Kept.gro", 600);
    s.file("Content/Kept/z_update.gro", 80);
    s
}

/// What the import never manages, lying in the folder of the copy: saves, profiles, settings, logs, pictures, levels, files nobody knows.
const NOT_OURS: [&str; 12] = [
    "Sam2.log",
    "settings.ini",
    "notes.txt",
    "Patch_02_068.gro.bak",
    "Saves/slot1.sav",
    "Bin/Engine.dll",
    "Content/CurrentMod.txt",
    "Content/DefaultMod.txt",
    "Content/Gone/thumb.tex",
    "Content/Players/Sam.plr",
    "Content/SeriousSam2/Players/Sam.plr",
    "Content/SeriousSam2/Levels/a/a.wld",
];

fn copy(source: &FakeSource, dest: &FakeDest) -> (Plan, CopyReport) {
    let plan = plan(source).unwrap();
    let report = copy_all(source, dest, &plan, &Progress::new(), &Cancel::default()).unwrap();
    (plan, report)
}

/// A folder as the first edition left it, with the files of the player's own around.
fn old_copy() -> FakeDest {
    let dest = FakeDest::new();
    copy(&old_source(), &dest);
    let mut dest = dest;
    for name in NOT_OURS {
        dest = dest.with_file(name, vec![7; 3]);
    }
    dest
}

fn gone() -> Vec<String> {
    let mut gone: Vec<String> = [
        "Patch_02_068.gro",
        "Content/SeriousSam2/Locales/rus/Old.tbl",
        "Content/SeriousSam2/Locales/rus/Content/SeriousSam2/Sounds/old.wav",
        "Content/Gone.mod",
        "Content/Gone.nfo",
        "Content/Gone/Gone.gro",
        "Content/Gone/ReplaceHistory.txt",
        "Content/Kept/old_update.gro",
    ]
    .map(String::from)
    .to_vec();
    gone.sort();
    gone
}

/// The folder as it is: every file, by name.
fn all(dest: &FakeDest) -> Vec<String> {
    dest.names()
}

/// T03-150: the folder holds what the new source holds, and the old patch, the other edition's language files, the uninstalled mod and the
/// update a mod no longer has are gone. This is the test that fails without [`clean_up`]: the older copy stays whole beside the new one.
#[test]
fn a_second_import_takes_away_what_the_new_source_does_not_have() {
    let dest = old_copy();
    let (plan, report) = copy(&new_source(), &dest);
    assert!(
        all(&dest).contains(&"Patch_02_068.gro".to_owned()),
        "a copy is only added to: the old patch is still there beside the new one"
    );
    assert_eq!(clean_up(&plan, &report, &dest), Cleanup::Removed(gone()));
    let after = all(&dest);
    for name in gone() {
        assert!(!after.contains(&name), "{name} should be gone");
    }
    for kept in [
        "All_PC_01.gro",
        "All_PC_02.gro",
        "Movies_PC_01.gro",
        "Patch_02_100_800000.gro",
        "Content/SeriousSam2/Locales/rus/Game.tbl",
        "Content/Kept.mod",
        "Content/Kept/Kept.gro",
        "Content/Kept/z_update.gro",
    ] {
        assert!(after.contains(&kept.to_owned()), "{kept} should stay");
    }
    // The folders that are empty now go; the one with a picture in it stays (nothing but empty folders is ever removed).
    let folders = dest.folders_removed();
    assert!(folders.contains(&"Content/Gone".to_owned()), "{folders:?}");
    assert!(
        folders.contains(&"Content/SeriousSam2/Locales/rus/Content/SeriousSam2/Sounds".to_owned()),
        "{folders:?}"
    );
    // And a second time there is nothing left to take.
    let (plan, report) = copy(&new_source(), &dest);
    assert_eq!(
        clean_up(&plan, &report, &dest),
        Cleanup::Removed(Vec::new())
    );
}

/// T03-150: what the import does not manage stays, whatever its name: saves, profiles, settings, logs, pictures, levels, files nobody knows.
#[test]
fn only_what_the_import_manages_is_taken_away() {
    let dest = old_copy();
    let (plan, report) = copy(&new_source(), &dest);
    let Cleanup::Removed(removed) = clean_up(&plan, &report, &dest) else {
        panic!("it should have run")
    };
    for name in NOT_OURS {
        assert!(
            !removed.contains(&name.to_owned()) && all(&dest).contains(&name.to_owned()),
            "{name} is not the import's"
        );
    }
    assert_eq!(removed, gone());
}

/// T03-150: the same rules decide what is taken as decide what is copied: every file a copy can hold is either planned or classed by `ss2_vfs`.
#[test]
fn the_files_that_may_go_are_exactly_the_ones_the_plan_could_have_copied() {
    for name in gone() {
        assert!(kind(&name).is_some(), "{name}");
    }
    for name in NOT_OURS {
        assert!(kind(name).is_none(), "{name}");
    }
    // Names that cannot be created below the folder are nothing at all.
    for name in [
        "../x.gro",
        "a/../b.gro",
        "/x.gro",
        "C:/x.gro",
        "x\\y.gro",
        "",
    ] {
        assert!(kind(name).is_none(), "{name:?}");
    }
    // The base game's own id is no mod.
    assert!(kind("Content/SeriousSam2.mod").is_none());
    assert!(kind("Content/SeriousSam2/x.gro").is_none());
}

/// T03-150: the names of the older copy that differ from the source's only in case are the same file.
#[test]
fn a_name_that_differs_only_in_case_is_the_same_file() {
    let dest = FakeDest::new();
    let mut old = new_source();
    old.file("all_pc_02.GRO", 2_000);
    copy(&old, &dest);
    let mut new = new_source();
    new.file("ALL_PC_02.gro", 2_000);
    let (plan, report) = copy(&new, &dest);
    // The plan has `All_PC_02.gro` twice in two spellings or once: either way no spelling of a wanted name is taken.
    let Cleanup::Removed(removed) = clean_up(&plan, &report, &dest) else {
        panic!()
    };
    assert!(
        removed.iter().all(|n| !n.to_lowercase().contains("all_pc")),
        "{removed:?}"
    );
}

// ---------------------------------------------------------------------------------------------------------------------------------
// Each case where nothing may be taken away

/// A copy that was stopped has no report: the copy returns an error and the older files stay.
#[test]
fn a_copy_that_failed_or_was_cancelled_takes_nothing_away() {
    let dest = old_copy();
    let before = all(&dest);
    let mut failing = new_source();
    failing.fail_opening("Patch_02_100_800000.gro");
    let plan_failing = plan(&failing).unwrap();
    let result = copy_all(
        &failing,
        &dest,
        &plan_failing,
        &Progress::new(),
        &Cancel::default(),
    );
    assert!(matches!(result, Err(ImportError::Source { .. })));
    let cancel = Cancel::default();
    cancel.request();
    let plan_ok = plan(&new_source()).unwrap();
    let result = copy_all(&new_source(), &dest, &plan_ok, &Progress::new(), &cancel);
    assert_eq!(result, Err(ImportError::Cancelled));
    // What the folder holds is only what was added (the archives that were copied before the failure), never less than before.
    for name in &before {
        assert!(all(&dest).contains(name), "{name}");
    }
}

/// A copy that went on from an earlier try (a piece, or only the mark) took a long time and is not "one whole new copy": nothing is taken.
#[test]
fn a_copy_that_went_on_from_an_earlier_try_takes_nothing_away() {
    for (what, dest) in [
        (
            "a piece",
            old_copy().with_part("Patch_02_100_800000.gro", vec![1; 5]),
        ),
        ("the mark", old_copy().with_mark()),
    ] {
        let before = all(&dest);
        let (plan, report) = copy(&new_source(), &dest);
        assert!(!report.clean_start, "{what}");
        let after_copy = all(&dest);
        assert_eq!(
            clean_up(&plan, &report, &dest),
            Cleanup::Kept(Kept::EarlierTry),
            "{what}"
        );
        assert_eq!(all(&dest), after_copy, "{what}");
        assert!(before.iter().all(|n| after_copy.contains(n)));
    }
    // A destination that cannot say reads as unfinished too.
    struct Silent(FakeDest);
    impl DestTree for Silent {
        fn len(&self, n: &str) -> Option<u64> {
            self.0.len(n)
        }
        fn create(&self, n: &str) -> std::io::Result<Box<dyn std::io::Write + Send>> {
            self.0.create(n)
        }
        fn commit(&self, n: &str) -> std::io::Result<()> {
            self.0.commit(n)
        }
        fn abandon(&self, n: &str) {
            self.0.abandon(n)
        }
        fn part_len(&self, n: &str) -> Option<u64> {
            self.0.part_len(n)
        }
        fn read_part(&self, n: &str, o: u64) -> std::io::Result<Box<dyn std::io::Read + Send>> {
            self.0.read_part(n, o)
        }
        fn append(&self, n: &str) -> std::io::Result<Box<dyn std::io::Write + Send>> {
            self.0.append(n)
        }
        fn remove(&self, n: &str) {
            self.0.remove(n)
        }
        fn free_space(&self) -> Option<u64> {
            None
        }
    }
    let silent = Silent(old_copy());
    let plan = plan(&new_source()).unwrap();
    let report = copy_all(
        &new_source(),
        &silent,
        &plan,
        &Progress::new(),
        &Cancel::default(),
    )
    .unwrap();
    assert_eq!(
        clean_up(&plan, &report, &silent),
        Cleanup::Kept(Kept::EarlierTry)
    );
}

/// A mod that could not be copied, or did not fit, is a copy that is not what the source holds.
#[test]
fn a_mod_that_failed_or_did_not_fit_takes_nothing_away() {
    let mut source = new_source();
    source.file("Content/Big/Big.gro", 5_000_000);
    // It did not fit: room for the game and the small mod, not the big one.
    let dest = old_copy().with_free(SPACE_MARGIN + 60 + 80 + 1_000);
    let before = all(&dest);
    let (plan, report) = copy(&source, &dest);
    assert!(
        report
            .mods_left
            .iter()
            .any(|m| m.reason == LeftReason::NotEnoughSpace),
        "{report:?}"
    );
    let after_copy = all(&dest);
    assert_eq!(
        clean_up(&plan, &report, &dest),
        Cleanup::Kept(Kept::ModNotCopied)
    );
    assert_eq!(all(&dest), after_copy);
    assert!(
        before
            .iter()
            .all(|n| after_copy.contains(n) || n.starts_with("Content/Big"))
    );
    // One of its files failed.
    let mut source = new_source();
    source.file("Content/Bad/Bad.gro", 500);
    source.fail_opening("Content/Bad/Bad.gro");
    let dest = old_copy();
    let (plan, report) = copy(&source, &dest);
    assert!(
        report
            .mods_left
            .iter()
            .any(|m| matches!(m.reason, LeftReason::Failed(_))),
        "{report:?}"
    );
    let after_copy = all(&dest);
    assert_eq!(
        clean_up(&plan, &report, &dest),
        Cleanup::Kept(Kept::ModNotCopied)
    );
    assert_eq!(all(&dest), after_copy);
}

/// A file of the plan that is not in the folder at its size: the copy is not whole.
#[test]
fn a_copy_that_is_not_whole_takes_nothing_away() {
    for damage in ["missing", "short"] {
        let dest = old_copy();
        let (plan, report) = copy(&new_source(), &dest);
        match damage {
            "missing" => dest.remove("All_PC_02.gro"),
            _ => {
                dest.remove("All_PC_02.gro");
                let mut w = dest.create("All_PC_02.gro").unwrap();
                std::io::Write::write_all(&mut w, &[0; 5]).unwrap();
                drop(w);
                dest.commit("All_PC_02.gro").unwrap();
            }
        }
        let before = all(&dest);
        assert_eq!(
            clean_up(&plan, &report, &dest),
            Cleanup::Kept(Kept::NotWhole("All_PC_02.gro".into())),
            "{damage}"
        );
        assert_eq!(all(&dest), before, "{damage}");
    }
    // A mod's file counts too.
    let dest = old_copy();
    let (plan, report) = copy(&new_source(), &dest);
    dest.remove("Content/Kept/z_update.gro");
    assert!(matches!(
        clean_up(&plan, &report, &dest),
        Cleanup::Kept(Kept::NotWhole(_))
    ));
}

/// A source that could not be listed in full, or has more than the walk looks at, may have more than the plan knows.
#[test]
fn a_source_that_was_not_listed_in_full_takes_nothing_away() {
    let cases: Vec<(&str, FakeSource, Kept)> = vec![
        (
            "the language folder",
            {
                let mut s = new_source();
                s.fail_listing("Content/SeriousSam2/Locales");
                s
            },
            Kept::SourceIncomplete,
        ),
        (
            "a folder below the language folder",
            {
                let mut s = new_source();
                s.fail_listing("Content/SeriousSam2/Levels");
                s
            },
            Kept::SourceIncomplete,
        ),
        (
            "Content itself",
            {
                let mut s = new_source();
                s.fail_listing("Content");
                s
            },
            Kept::SourceIncomplete,
        ),
        // The mod whose folder cannot be listed is named as not copied, which stops it as well.
        (
            "the folder of a mod",
            {
                let mut s = new_source();
                s.fail_listing("Content/Kept");
                s
            },
            Kept::ModNotCopied,
        ),
        (
            "too many mods",
            {
                let mut s = new_source();
                for i in 0..70 {
                    s.file(&format!("Content/m{i:02}/m{i:02}.gro"), 5);
                }
                s
            },
            Kept::SourceIncomplete,
        ),
        (
            "too many files in a mod",
            {
                let mut s = new_source();
                for i in 0..300 {
                    s.file(&format!("Content/Kept/z{i:03}.gro"), 1);
                }
                s
            },
            Kept::SourceIncomplete,
        ),
    ];
    for (what, source, why) in cases {
        let dest = old_copy();
        let (plan, report) = copy(&source, &dest);
        assert!(!plan.judged.complete, "{what}");
        let after_copy = all(&dest);
        assert_eq!(
            clean_up(&plan, &report, &dest),
            Cleanup::Kept(why),
            "{what}"
        );
        assert_eq!(all(&dest), after_copy, "{what}");
        // The plan alone says the same for every case but the one that the copy's report is needed for.
        if what != "the folder of a mod" {
            assert_eq!(find(&plan, &dest), Err(Kept::SourceIncomplete), "{what}");
        }
    }
}

/// T03-154: Android may answer with a row it could not read, or while it is still looking for more, or with nothing at all for a folder that
/// has files. Such an answer is no word that the files of the older copy are gone from the source.
#[test]
fn a_listing_with_gaps_or_with_nothing_in_it_takes_nothing_away() {
    let gap = |folder: &str| {
        let mut s = new_source();
        s.raw_entry(folder, "", 0);
        s
    };
    // The folder is there and answers with an empty list.
    let bare = |keep: &str, folder: &str| {
        let mut s = FakeSource::new("Serious Sam 2");
        s.file("All_PC_01.gro", 3_000);
        s.file("All_PC_02.gro", 2_000);
        s.file("Movies_PC_01.gro", 1_000);
        s.file("Patch_02_100_800000.gro", 60);
        if !keep.is_empty() {
            s.file(keep, 10);
        }
        s.empty_folder(folder);
        s
    };
    for (what, source) in [
        ("a gap beside the archives", gap("")),
        ("a gap in Content", gap("Content")),
        ("a gap in Content/SeriousSam2", gap("Content/SeriousSam2")),
        (
            "a gap in a language folder",
            gap("Content/SeriousSam2/Locales/rus"),
        ),
        ("a gap in a mod", gap("Content/Kept")),
        ("an empty Content", bare("", "Content")),
        (
            "an empty Content/SeriousSam2",
            bare("Content/Kept/Kept.gro", "Content/SeriousSam2"),
        ),
    ] {
        let dest = old_copy();
        let (plan, report) = copy(&source, &dest);
        let after_copy = all(&dest);
        assert_eq!(
            clean_up(&plan, &report, &dest),
            Cleanup::Kept(Kept::SourceIncomplete),
            "{what}"
        );
        assert_eq!(all(&dest), after_copy, "{what}");
    }
}

/// A hand-made plan, and one of an older version of the app, judge nothing.
#[test]
fn a_plan_that_judged_nothing_takes_nothing_away() {
    let dest = old_copy();
    let (mut plan, report) = copy(&new_source(), &dest);
    plan.judged = crate::plan::Judged::default();
    let after_copy = all(&dest);
    assert_eq!(
        clean_up(&plan, &report, &dest),
        Cleanup::Kept(Kept::SourceIncomplete)
    );
    assert_eq!(all(&dest), after_copy);
}

/// A source without a base archive the copy has, or with an older patch, is a cut-short or older game, not a newer one.
#[test]
fn a_source_that_lacks_a_base_archive_or_is_older_takes_nothing_away() {
    let mut lacking_plan = FakeSource::new("Serious Sam 2");
    lacking_plan.file("All_PC_01.gro", 3_000);
    lacking_plan.file("Patch_02_100_800000.gro", 60);
    let mut no_patch = FakeSource::new("Serious Sam 2");
    no_patch.file("All_PC_01.gro", 3_000);
    no_patch.file("All_PC_02.gro", 2_000);
    no_patch.file("Movies_PC_01.gro", 1_000);
    no_patch.file("Content/SeriousSam2/Levels/a/a.wld", 11);
    for (what, source, why) in [
        (
            "without Movies_PC_01.gro",
            lacking_plan,
            Kept::SourceLacks("All_PC_02.gro".into()),
        ),
        ("with no patch", no_patch, Kept::SourceOlder),
    ] {
        let dest = old_copy();
        let (plan, report) = copy(&source, &dest);
        let after_copy = all(&dest);
        assert_eq!(
            clean_up(&plan, &report, &dest),
            Cleanup::Kept(why),
            "{what}"
        );
        assert_eq!(all(&dest), after_copy, "{what}");
    }
    // An older patch than the copy's: the copy first got the newer one.
    let dest = FakeDest::new();
    let mut newer = new_source();
    newer.file("Patch_02_100_800000.gro", 60);
    copy(&newer, &dest);
    let mut older_only = FakeSource::new("Serious Sam 2");
    older_only.file("All_PC_01.gro", 3_000);
    older_only.file("All_PC_02.gro", 2_000);
    older_only.file("Movies_PC_01.gro", 1_000);
    older_only.file("Patch_02_068.gro", 50);
    older_only.file("Content/SeriousSam2/Levels/a/a.wld", 11);
    let (plan, report) = copy(&older_only, &dest);
    let after_copy = all(&dest);
    assert_eq!(
        clean_up(&plan, &report, &dest),
        Cleanup::Kept(Kept::SourceOlder)
    );
    assert_eq!(all(&dest), after_copy);
}

/// A folder of the copy that cannot be listed in full is not judged.
#[test]
fn a_copy_that_cannot_be_listed_takes_nothing_away() {
    let dest = old_copy().unlistable();
    let (plan, report) = copy(&new_source(), &dest);
    let after_copy = all(&dest);
    assert_eq!(
        clean_up(&plan, &report, &dest),
        Cleanup::Kept(Kept::CannotList)
    );
    assert_eq!(all(&dest), after_copy);
}

/// A source that cannot speak for a kind of file takes none of that kind: no `Content/SeriousSam2` is no word on language files, no `Content` is
/// no word on mods; the archives it does speak for.
#[test]
fn a_source_without_the_folder_of_a_kind_takes_none_of_that_kind() {
    let mut trimmed = FakeSource::new("Serious Sam 2");
    trimmed.file("All_PC_01.gro", 3_000);
    trimmed.file("All_PC_02.gro", 2_000);
    trimmed.file("Movies_PC_01.gro", 1_000);
    trimmed.file("Patch_02_100_800000.gro", 60);
    let dest = old_copy();
    let (plan, report) = copy(&trimmed, &dest);
    assert!(plan.judged.complete && !plan.judged.languages && !plan.judged.mods);
    let Cleanup::Removed(removed) = clean_up(&plan, &report, &dest) else {
        panic!()
    };
    assert_eq!(
        removed,
        ["Patch_02_068.gro"],
        "only the archive that is judged"
    );
    for name in [
        "Content/Gone/Gone.gro",
        "Content/Gone.mod",
        "Content/Kept/old_update.gro",
        "Content/SeriousSam2/Locales/rus/Old.tbl",
    ] {
        assert!(all(&dest).contains(&name.to_owned()), "{name}");
    }
    // With `Content` but no language folder: the mods are judged, the language files are not.
    let mut with_content = trimmed.clone();
    with_content.file("Content/Other/readme.txt", 1);
    let dest = old_copy();
    let (plan, report) = copy(&with_content, &dest);
    assert!(plan.judged.mods && !plan.judged.languages);
    let Cleanup::Removed(removed) = clean_up(&plan, &report, &dest) else {
        panic!()
    };
    assert!(
        removed.contains(&"Content/Gone/Gone.gro".to_owned()),
        "{removed:?}"
    );
    assert!(
        !removed.iter().any(|n| n.contains("SeriousSam2")),
        "{removed:?}"
    );
}

/// A mod the source has but did not copy (it needs program code of its own) keeps the files of the older copy, and so does a folder of `Content`
/// that is no mod.
#[test]
fn a_mod_the_source_has_but_did_not_copy_keeps_what_it_had() {
    let dest = FakeDest::new();
    let mut old = new_source();
    old.text_file("Content/Native.mod", DATA_MOD);
    old.file("Content/Native/Native.gro", 300);
    old.file("Content/Plain/readme.txt", 1);
    copy(&old, &dest);
    let mut new = new_source();
    new.text_file("Content/Native.mod", NATIVE_MOD);
    new.file("Content/Native/Native.gro", 300);
    new.file("Content/Plain/readme.txt", 1);
    let (plan, report) = copy(&new, &dest);
    assert!(
        plan.mods_left
            .iter()
            .any(|m| matches!(m.reason, LeftReason::NativeCode(_)))
    );
    assert_eq!(
        clean_up(&plan, &report, &dest),
        Cleanup::Removed(Vec::new())
    );
    assert!(all(&dest).contains(&"Content/Native/Native.gro".to_owned()));
    assert!(all(&dest).contains(&"Content/Native.mod".to_owned()));
}

/// The part of the rules that needs no report says what would go, so the page can announce it; and it gives the same answer as the clean-up.
#[test]
fn the_preview_names_what_the_clean_up_takes() {
    let dest = old_copy();
    let plan_new = plan(&new_source()).unwrap();
    assert_eq!(find(&plan_new, &dest), Ok(gone()));
    let (plan_new, report) = copy(&new_source(), &dest);
    assert_eq!(
        clean_up(&plan_new, &report, &dest),
        Cleanup::Removed(gone())
    );
    assert_eq!(find(&plan_new, &dest), Ok(Vec::new()));
    assert_eq!(find(&Plan::default(), &dest), Err(Kept::SourceIncomplete));
}

// ---------------------------------------------------------------------------------------------------------------------------------
// On real folders

mod on_disk {
    use super::*;
    use crate::fs::{FsDest, FsSource};
    use std::fs;
    use std::path::Path;

    fn write(dir: &Path, rel: &str, content: &[u8]) {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn write_all(dir: &Path, files: &[(&str, &[u8])]) {
        for (name, content) in files {
            write(dir, name, content);
        }
    }

    fn import(from: &Path, to: &Path) -> (Plan, CopyReport, FsDest) {
        let source = FsSource::new(from);
        let dest = FsDest::new(to);
        let plan = plan(&source).unwrap();
        let report = copy_all(&source, &dest, &plan, &Progress::new(), &Cancel::default()).unwrap();
        dest.finish().unwrap();
        (plan, report, dest)
    }

    fn old_on_disk(dir: &Path) {
        write_all(
            dir,
            &[
                ("Sam/All_PC_01.gro", b"base"),
                ("Sam/Patch_02_068.gro", b"old patch"),
                ("Sam/Content/SeriousSam2/Locales/rus/Old.tbl", b"old"),
                ("Sam/Content/SeriousSam2/Locales/rus/Game.tbl", b"game"),
                ("Sam/Content/Gone.mod", DATA_MOD.as_bytes()),
                ("Sam/Content/Gone/Gone.gro", b"gone"),
                ("Sam/Content/Gone/ReplaceHistory.txt", b"\"a\" \"b\""),
                ("Sam/Content/Old2/Old2.gro", b"gone too"),
            ],
        );
    }

    fn new_on_disk(dir: &Path) {
        write_all(
            dir,
            &[
                ("Sam/All_PC_01.gro", b"base"),
                ("Sam/Patch_02_100_800000.gro", b"new patch"),
                ("Sam/Content/SeriousSam2/Locales/rus/Game.tbl", b"game"),
                ("Sam/Content/SeriousSam2/Levels/a.wld", b"w"),
            ],
        );
    }

    fn files_below(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        fn walk(dir: &Path, rel: &str, out: &mut Vec<String>) {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let name = format!("{rel}{}", entry.file_name().to_string_lossy());
                if entry.file_type().unwrap().is_dir() {
                    out.push(format!("{name}/"));
                    walk(&entry.path(), &format!("{name}/"), out);
                } else {
                    out.push(name);
                }
            }
        }
        walk(dir, "", &mut out);
        out.sort();
        out
    }

    #[test]
    fn a_folder_is_cleaned_to_what_the_new_source_holds_and_the_players_files_stay() {
        let (a, b, to) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        old_on_disk(a.path());
        new_on_disk(b.path());
        let dest_dir = to.path().join("game-data");
        import(&a.path().join("Sam"), &dest_dir);
        // What lies there that is not the import's: a save, a setting, a log, a piece of a file nobody planned, a picture of a mod.
        write_all(
            &dest_dir,
            &[
                ("saves/slot1.sav", b"s"),
                ("Sam2.ini", b"i"),
                ("Sam2.log", b"l"),
                ("Patch_02_068.gro.bak", b"b"),
                ("Content/CurrentMod.txt", b"c"),
                ("Content/Gone/thumb.tex", b"t"),
                ("Content/SeriousSam2/Players/Sam.plr", b"p"),
            ],
        );
        let (plan, report, dest) = import(&b.path().join("Sam"), &dest_dir);
        let Cleanup::Removed(removed) = clean_up(&plan, &report, &dest) else {
            panic!("it should have run")
        };
        assert_eq!(
            removed,
            [
                "Content/Gone.mod",
                "Content/Gone/Gone.gro",
                "Content/Gone/ReplaceHistory.txt",
                "Content/Old2/Old2.gro",
                "Content/SeriousSam2/Locales/rus/Old.tbl",
                "Patch_02_068.gro"
            ]
        );
        assert_eq!(
            files_below(&dest_dir),
            [
                "All_PC_01.gro",
                "Content/",
                "Content/CurrentMod.txt",
                // Its picture keeps its folder; the other empty folder is gone.
                "Content/Gone/",
                "Content/Gone/thumb.tex",
                "Content/SeriousSam2/",
                "Content/SeriousSam2/Locales/",
                "Content/SeriousSam2/Locales/rus/",
                "Content/SeriousSam2/Locales/rus/Game.tbl",
                "Content/SeriousSam2/Players/",
                "Content/SeriousSam2/Players/Sam.plr",
                "Patch_02_068.gro.bak",
                "Patch_02_100_800000.gro",
                "Sam2.ini",
                "Sam2.log",
                "saves/",
                "saves/slot1.sav",
            ],
            "the folder is the source's files and the player's own"
        );
    }

    /// Makes a link at `link` to `target`; `false` where the system does not let this user (a PC without the right).
    fn link(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(target, link);
        #[cfg(windows)]
        let made = if target.is_dir() {
            std::os::windows::fs::symlink_dir(target, link)
        } else {
            std::os::windows::fs::symlink_file(target, link)
        };
        made.is_ok()
    }

    #[test]
    fn a_link_is_never_followed_out_of_the_folder() {
        let (a, b, to, outside) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        old_on_disk(a.path());
        new_on_disk(b.path());
        let dest_dir = to.path().join("game-data");
        import(&a.path().join("Sam"), &dest_dir);
        // A folder of another place that looks like a mod's, a language folder and the top, and a file that looks like an archive.
        write_all(
            outside.path(),
            &[
                ("mod/Outside.gro", b"o"),
                ("mod/ReplaceHistory.txt", b"o"),
                ("lang/Out.tbl", b"o"),
                ("top.gro", b"o"),
                ("all/Another.gro", b"o"),
            ],
        );
        let made = [
            link(
                &outside.path().join("mod"),
                &dest_dir.join("Content/Linked"),
            ),
            link(
                &outside.path().join("lang"),
                &dest_dir.join("Content/SeriousSam2/Locales/linked"),
            ),
            link(&outside.path().join("top.gro"), &dest_dir.join("Evil.gro")),
            link(
                &outside.path().join("all"),
                &dest_dir.join("Content/SeriousSam2/all"),
            ),
        ];
        if !made.iter().all(|m| *m) {
            eprintln!("SKIPPED: this user cannot make links");
            return;
        }
        let (plan, report, dest) = import(&b.path().join("Sam"), &dest_dir);
        let Cleanup::Removed(removed) = clean_up(&plan, &report, &dest) else {
            panic!("it should have run")
        };
        assert!(
            removed.iter().all(|n| !n.contains("Linked")
                && !n.contains("linked")
                && n != "Evil.gro"
                && !n.contains("/all/")),
            "{removed:?}"
        );
        assert_eq!(
            files_below(outside.path()),
            [
                "all/",
                "all/Another.gro",
                "lang/",
                "lang/Out.tbl",
                "mod/",
                "mod/Outside.gro",
                "mod/ReplaceHistory.txt",
                "top.gro"
            ]
        );
        // A path through a link is refused by the removal itself, even when the caller names it.
        dest.remove("Content/Linked/Outside.gro");
        dest.remove("Evil.gro");
        dest.remove_folder("Content/Linked");
        assert!(outside.path().join("mod/Outside.gro").is_file());
        assert!(outside.path().join("top.gro").is_file());
        assert!(outside.path().join("mod").is_dir());
    }

    #[test]
    fn a_folder_with_too_many_folders_is_not_listed() {
        let to = tempfile::tempdir().unwrap();
        for i in 0..4_100 {
            fs::create_dir_all(to.path().join(format!("Content/m{i}"))).unwrap();
        }
        assert_eq!(FsDest::new(to.path()).list_files(), None);
        let few = tempfile::tempdir().unwrap();
        write(few.path(), "Content/m/m.gro", b"x");
        write(few.path(), "a.gro", b"x");
        write(few.path(), "deeper/not.gro", b"x");
        assert_eq!(
            FsDest::new(few.path()).list_files().unwrap(),
            ["Content/m/m.gro", "a.gro"],
            "only the places an import writes to are looked at"
        );
        assert_eq!(
            FsDest::new(few.path().join("nothing"))
                .list_files()
                .unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_folder_that_is_not_empty_is_not_removed() {
        let to = tempfile::tempdir().unwrap();
        write(to.path(), "Content/Mod/keep.tex", b"x");
        write(to.path(), "Content/Empty/.keep", b"x");
        fs::remove_file(to.path().join("Content/Empty/.keep")).unwrap();
        let dest = FsDest::new(to.path());
        dest.remove_folder("Content/Mod");
        dest.remove_folder("Content/Empty");
        dest.remove_folder("../elsewhere");
        assert!(to.path().join("Content/Mod/keep.tex").is_file());
        assert!(!to.path().join("Content/Empty").exists());
    }
}
