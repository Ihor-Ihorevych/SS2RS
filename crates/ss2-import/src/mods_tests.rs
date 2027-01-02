//! The mods of an install in the plan and in the copy (T03-061), on fake trees.

use std::io::Read;

use crate::copy::{CopyReport, SPACE_MARGIN, copy_all};
use crate::error::ImportError;
use crate::fake::{FakeDest, FakeSource, pattern};
use crate::plan::{LeftReason, Plan, plan};
use crate::progress::{Cancel, Progress};
use crate::tree::{SourceEntry, SourceTree};

const DATA_MOD: &str = "MODULES = \r\n  Sam2Game\r\n  <TOOLS>Sam2GameGui\r\n;\r\n";
const ALPHA_NFO: &str = "NAME = \"Alpha\" ;";
const NATIVE_MOD: &str = "MODULES = InSamnity2Game <TOOLS>Sam2GameGui ;";

/// The game with a few base archives, and nothing else.
fn game() -> FakeSource {
    let mut s = FakeSource::new("Serious Sam 2");
    s.file("All_PC_01.gro", 3_000);
    s.file("Patch_02_100_800000.gro", 100);
    s
}

/// The game, and the mod `Alpha` as a retail install has it: descriptors loose, two archives, a replace history, and what is not part
/// of a mod: its updater state, a text, a loose level, the selection files, a program.
fn with_alpha() -> FakeSource {
    let mut s = game();
    s.text_file("Content/Alpha.mod", DATA_MOD);
    s.text_file("Content/Alpha.nfo", ALPHA_NFO);
    s.file("Content/Alpha/Alpha.gro", 5_000);
    s.file("Content/Alpha/z_AlphaUpdate_01.gro", 700);
    s.file("Content/Alpha/ReplaceHistory.txt", 40);
    s.file("Content/Alpha/Updater/CurrentVersion.DAT", 3);
    s.file("Content/Alpha/ChapterMaxes.txt", 9);
    s.file("Content/Alpha/Levels/a.wld", 11);
    s.file("Content/Alpha/Alpha.dll", 12);
    s.text_file("Content/CurrentMod.txt", "CURRENTMOD = Alpha.mod ;");
    s.file("Content/DefaultMod.txt", 30);
    s.file("Content/Profiles/a/Profile.txt", 5);
    s.file("Bin/Sam2.exe", 5);
    s
}

fn names(files: &[crate::plan::PlanFile]) -> Vec<&str> {
    files.iter().map(|f| f.name.as_str()).collect()
}

fn run(s: &dyn SourceTree, d: &FakeDest) -> (Result<CopyReport, ImportError>, Progress) {
    let progress = Progress::new();
    let report = copy_all(s, d, &plan(s).unwrap(), &progress, &Cancel::default());
    (report, progress)
}

/// A source that asks for a cancel when the file `id` is opened for the first time.
struct CancelsAt<'a> {
    inner: &'a FakeSource,
    id: &'a str,
    cancel: &'a Cancel,
}

impl SourceTree for CancelsAt<'_> {
    fn root(&self) -> String {
        self.inner.root()
    }
    fn label(&self) -> String {
        self.inner.label()
    }
    fn list(&self, dir: &str) -> Result<Vec<SourceEntry>, ImportError> {
        self.inner.list(dir)
    }
    fn open(&self, id: &str) -> Result<Box<dyn Read + Send>, ImportError> {
        if id == self.id {
            self.cancel.request();
        }
        self.inner.open(id)
    }
}

#[test]
fn a_mod_is_planned_with_exactly_the_files_the_engine_reads_and_its_descriptors_last() {
    let p = plan(&with_alpha()).unwrap();
    assert_eq!(p.files.len(), 2, "the game's own files are what they were");
    assert_eq!(p.mods.len(), 1);
    assert_eq!(p.mods[0].id, "Alpha");
    assert_eq!(
        names(&p.mods[0].files),
        [
            "Content/Alpha/Alpha.gro",
            "Content/Alpha/z_AlphaUpdate_01.gro",
            "Content/Alpha/ReplaceHistory.txt",
            "Content/Alpha.nfo",
            "Content/Alpha.mod",
        ]
    );
    assert_eq!(
        p.mods[0].total_bytes(),
        5_000 + 700 + 40 + ALPHA_NFO.len() as u64 + DATA_MOD.len() as u64
    );
    assert!(p.mods_left.is_empty());
    // The size counts for the whole copy.
    assert_eq!(p.total_bytes(), 3_100 + p.mods[0].total_bytes());
    assert_eq!(p.total_files(), 7);
    // Nothing the engine does not read is in it, whatever else lies in `Content`.
    let all: Vec<&str> = p.mods[0].files.iter().map(|f| f.name.as_str()).collect();
    for never in [
        "CurrentMod",
        "DefaultMod",
        "Updater",
        "ChapterMaxes",
        ".wld",
        ".dll",
        "Profile",
        "Bin",
    ] {
        assert!(all.iter().all(|n| !n.contains(never)), "{never}: {all:?}");
    }
    assert!(all.iter().all(|n| ss2_vfs::is_mod_path(n)));
}

#[test]
fn an_install_without_mods_plans_what_it_always_did() {
    let p = plan(&game()).unwrap();
    assert_eq!(
        names(&p.files),
        ["All_PC_01.gro", "Patch_02_100_800000.gro"]
    );
    assert!(p.mods.is_empty() && p.mods_left.is_empty());
    assert_eq!(p.total_bytes(), 3_100);
    // Folders and files of `Content` that are no mod do not make one.
    let mut s = game();
    s.file("Content/SeriousSam2/Levels/a.wld", 1);
    s.file("Content/SeriousSam2/Patch.gro", 1);
    s.file("Content/Profiles/a/Profile.txt", 1);
    s.file("Content/Sam2.ini", 1);
    s.file("Content/CurrentMod.txt", 1);
    let p = plan(&s).unwrap();
    assert!(p.mods.is_empty() && p.mods_left.is_empty(), "{p:?}");
}

#[test]
fn two_mods_are_two_units_in_id_order() {
    let mut s = with_alpha();
    s.text_file("Content/Beta.mod", DATA_MOD);
    s.file("Content/Beta/Beta.gro", 900);
    // A mod whose descriptor is only inside its archive: copied, the engine reads it from there.
    s.file("Content/Aardvark/Aardvark.gro", 10);
    let p = plan(&s).unwrap();
    let ids: Vec<&str> = p.mods.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["Aardvark", "Alpha", "Beta"]);
    assert_eq!(names(&p.mods[0].files), ["Content/Aardvark/Aardvark.gro"]);
    assert_eq!(
        names(&p.mods[2].files),
        ["Content/Beta/Beta.gro", "Content/Beta.mod"]
    );
}

#[test]
fn a_mod_with_program_code_of_its_own_is_left_behind_by_name() {
    let mut s = game();
    s.text_file("Content/InSamnity2.mod", NATIVE_MOD);
    s.file("Content/InSamnity2/InSamnity2.gro", 187_000_000);
    s.file("Content/InSamnity2/z_InSamnity2Update_08.gro", 5_000);
    let p = plan(&s).unwrap();
    assert!(p.mods.is_empty());
    assert_eq!(
        p.mods_left,
        [crate::plan::LeftMod {
            id: "InSamnity2".into(),
            reason: LeftReason::NativeCode(vec!["InSamnity2Game".into()])
        }]
    );
    assert_eq!(
        p.mods_left[0].describe(),
        "InSamnity2 (a mod that needs program code this game cannot run)"
    );
    assert_eq!(p.total_bytes(), 3_100, "not a byte of it counts");
}

#[test]
fn a_mod_whose_descriptor_is_inside_its_archive_is_known_by_its_game_module_in_bin() {
    let mut s = game();
    s.file("Content/InSamnity2/InSamnity2.gro", 187_000_000);
    s.file("Bin/InSamnity2Game.dll", 6_000_000);
    s.file("Bin/Sam2Game.dll", 5_000_000);
    s.file("Content/Fine/Fine.gro", 5);
    let p = plan(&s).unwrap();
    assert_eq!(
        p.mods.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["Fine"]
    );
    assert_eq!(
        p.mods_left[0].reason,
        LeftReason::NativeCode(vec!["InSamnity2Game".into()])
    );
}

#[test]
fn a_mod_without_an_archive_or_with_a_descriptor_that_cannot_be_used_is_left_behind() {
    let mut s = game();
    s.text_file("Content/Ghost.mod", DATA_MOD);
    s.text_file("Content/Ghost.nfo", "NAME = \"G\" ;");
    s.file("Content/Hollow/readme.txt", 1);
    s.text_file("Content/Broken.mod", "this is not a descriptor");
    s.file("Content/Broken/Broken.gro", 50);
    let p = plan(&s).unwrap();
    assert!(p.mods.is_empty());
    let left: Vec<(&str, &LeftReason)> = p
        .mods_left
        .iter()
        .map(|m| (m.id.as_str(), &m.reason))
        .collect();
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(matches!(left[0], ("Broken", LeftReason::BadDescriptor(_))));
    assert_eq!(left[1], ("Ghost", &LeftReason::NoArchive));
}

#[test]
fn hostile_names_leave_the_mod_out_and_never_reach_the_plan() {
    let mut s = game();
    s.file("Content/Evil/Evil.gro", 5);
    s.raw_entry("Content/Evil", "..\\..\\x.gro", 3);
    s.file("Content/Fine/Fine.gro", 5);
    s.raw_entry("Content/Fine", "a/b.txt", 3);
    s.raw_entry("Content", "..", 3);
    s.raw_entry("Content", "c:evil.mod", 3);
    let p = plan(&s).unwrap();
    assert_eq!(
        p.mods.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["Fine"]
    );
    assert_eq!(p.mods_left.len(), 1);
    assert_eq!(p.mods_left[0].reason, LeftReason::UnsafeName);
    assert!(
        p.mods[0]
            .files
            .iter()
            .all(|f| crate::plan::safe_path(&f.name))
    );
}

#[test]
fn names_that_differ_only_in_case_are_one_file_and_the_folder_is_spelled_as_the_engine_looks_for_it()
 {
    let mut s = game();
    s.file("content/ALPHA/alpha.GRO", 8);
    s.file("content/ALPHA/Alpha.gro", 9);
    s.file("Content/Alpha/ALPHA.gro", 10);
    s.text_file("content/alpha.MOD", DATA_MOD);
    let p = plan(&s).unwrap();
    assert_eq!(p.mods.len(), 1, "{:?}", p.mods);
    let files = names(&p.mods[0].files);
    // One archive, under a folder spelled `Content` whatever the source's was, and the names as the source spells them.
    assert_eq!(files.len(), 2, "{files:?}");
    assert!(files[0].starts_with("Content/") && files[0].to_lowercase().ends_with("alpha.gro"));
    assert_eq!(files[1], "Content/alpha.MOD");
}

#[test]
fn the_picture_the_nfo_names_is_copied_when_it_lies_in_the_mods_folder_and_is_small() {
    let mut s = game();
    s.text_file("Content/Pic.mod", DATA_MOD);
    s.text_file(
        "Content/Pic.nfo",
        "NAME = \"P\" ;\nTHUMBNAIL = \"Content/Pic/Pic_Thumbnail.tex\" ;",
    );
    s.file("Content/Pic/Pic.gro", 5);
    s.file("Content/Pic/pic_thumbnail.TEX", 300);
    s.file("Content/Pic/other.tex", 300);
    let p = plan(&s).unwrap();
    assert_eq!(
        names(&p.mods[0].files),
        [
            "Content/Pic/Pic.gro",
            "Content/Pic/pic_thumbnail.TEX",
            "Content/Pic.nfo",
            "Content/Pic.mod"
        ]
    );
    // T03-173: the same with letters outside the English alphabet.
    let mut winter = game();
    winter.text_file("Content/Зима.mod", DATA_MOD);
    winter.text_file(
        "Content/Зима.nfo",
        "NAME = \"P\" ;\nTHUMBNAIL = \"Content/Зима/Картинка.tex\" ;",
    );
    winter.file("Content/Зима/Зима.gro", 5);
    winter.file("Content/Зима/Картинка.tex", 300);
    let copied = names(&plan(&winter).unwrap().mods[0].files).join(" ");
    assert!(copied.contains("Картинка.tex"), "{copied}");
    // Too large, or in another folder: not copied (the page then shows none).
    let mut big = s.clone();
    big.announce(
        "Content/Pic/pic_thumbnail.TEX",
        ss2_vfs::MAX_MOD_THUMBNAIL + 1,
    );
    assert_eq!(plan(&big).unwrap().mods[0].files.len(), 3);
    let mut elsewhere = s.clone();
    elsewhere.text_file(
        "Content/Pic.nfo",
        "THUMBNAIL = \"Content/SeriousSam2/Pic_Thumbnail.tex\" ;",
    );
    assert_eq!(plan(&elsewhere).unwrap().mods[0].files.len(), 3);
}

#[test]
fn a_folder_that_cannot_be_listed_does_not_stop_the_plan() {
    let mut s = with_alpha();
    s.fail_listing("Content/Alpha");
    let p = plan(&s).unwrap();
    assert_eq!(p.files.len(), 2);
    assert!(p.mods.is_empty(), "no archive can be seen");
    assert!(
        matches!(p.mods_left[0].reason, LeftReason::Failed(_)),
        "{:?}",
        p.mods_left
    );
    let mut content = with_alpha();
    content.fail_listing("Content");
    let p = plan(&content).unwrap();
    assert_eq!((p.files.len(), p.mods.len()), (2, 0));
}

#[test]
fn too_many_mods_or_files_are_bounded() {
    let mut s = game();
    for i in 0..80 {
        s.file(&format!("Content/M{i:03}/M{i:03}.gro"), 1);
    }
    let p = plan(&s).unwrap();
    assert_eq!(p.mods.len(), 64);
    assert_eq!(p.mods_left.len(), 16);
    assert!(p.mods_left.iter().all(|m| m.reason == LeftReason::TooMany));
    let mut wide = game();
    for i in 0..300 {
        wide.file(&format!("Content/Wide/p{i:03}.gro"), 1);
    }
    let p = plan(&wide).unwrap();
    assert!(p.mods.is_empty());
    assert_eq!(p.mods_left[0].reason, LeftReason::TooMany);
}

#[test]
fn the_whole_copy_has_the_game_then_the_mods_byte_for_byte_and_counts_them_all() {
    let s = with_alpha();
    let d = FakeDest::new();
    let (report, progress) = run(&s, &d);
    let report = report.unwrap();
    assert_eq!((report.copied, report.mods), (7, 1));
    assert!(report.mods_left.is_empty());
    assert_eq!(
        d.file("Content/Alpha/Alpha.gro").unwrap(),
        pattern("Alpha.gro", 5_000)
    );
    assert_eq!(
        d.file("Content/Alpha.mod").unwrap(),
        DATA_MOD.as_bytes(),
        "a descriptor is copied as it is"
    );
    assert_eq!(d.names().len(), 7);
    assert!(d.parts().is_empty());
    let created = d.created();
    assert_eq!(&created[..2], ["All_PC_01.gro", "Patch_02_100_800000.gro"]);
    assert_eq!(
        created.last().unwrap(),
        "Content/Alpha.mod",
        "the descriptor is written last"
    );
    let snap = progress.snapshot();
    let total = 3_100 + 5_000 + 700 + 40 + ALPHA_NFO.len() as u64 + DATA_MOD.len() as u64;
    assert_eq!((snap.files_done, snap.files_total), (7, 7));
    assert_eq!((snap.bytes_done, snap.bytes_total), (total, total));
    assert_eq!(snap.fraction(), 1.0);
    // The copy is what the finder takes for a mod: exactly the allowed files and the base archives are there.
    for name in d.names() {
        assert!(ss2_vfs::is_mod_path(&name) || !name.contains('/'), "{name}");
    }
}

#[test]
fn choosing_the_folder_again_copies_only_the_mods_that_are_missing() {
    let s = with_alpha();
    // A copy made before this change: the game's archives only.
    let d = FakeDest::new()
        .with_file("All_PC_01.gro", pattern("All_PC_01.gro", 3_000))
        .with_file(
            "Patch_02_100_800000.gro",
            pattern("Patch_02_100_800000.gro", 100),
        );
    let (report, progress) = run(&s, &d);
    let report = report.unwrap();
    assert_eq!((report.resumed, report.copied, report.mods), (2, 5, 1));
    assert_eq!(d.created().len(), 5, "the game is not written again");
    assert_eq!(
        progress.snapshot().bytes_done,
        progress.snapshot().bytes_total
    );
    // And once more: nothing at all.
    let again = FakeDest::new().with_free(0);
    assert!(
        run(&s, &again).0.is_err(),
        "an empty storage has no room for the game"
    );
    let (report, _) = run(&s, &d);
    let report = report.unwrap();
    assert_eq!((report.copied, report.resumed, report.mods), (0, 7, 1));
}

#[test]
fn a_mod_file_that_cannot_be_read_takes_the_mod_away_and_never_fails_the_game() {
    let mut s = with_alpha();
    s.text_file("Content/Beta.mod", DATA_MOD);
    s.file("Content/Beta/Beta.gro", 900);
    s.fail_reading("Content/Alpha/z_AlphaUpdate_01.gro", 100);
    let d = FakeDest::new();
    let (report, progress) = run(&s, &d);
    let report = report.expect("the game's import goes through");
    assert_eq!(report.mods, 1, "Beta is whole");
    assert_eq!(report.mods_left.len(), 1);
    assert_eq!(report.mods_left[0].id, "Alpha");
    assert!(matches!(report.mods_left[0].reason, LeftReason::Failed(_)));
    // Not a file of Alpha is left (the engine would mount half of it), no piece either; the game and Beta are.
    let mut have = d.names();
    have.sort();
    assert_eq!(
        have,
        [
            "All_PC_01.gro",
            "Content/Beta.mod",
            "Content/Beta/Beta.gro",
            "Patch_02_100_800000.gro"
        ]
    );
    assert!(d.parts().is_empty());
    // The numbers are those of what is there.
    let snap = progress.snapshot();
    assert_eq!(snap.files_done, snap.files_total);
    assert_eq!(snap.bytes_done, snap.bytes_total);
    assert_eq!(snap.bytes_total, 3_100 + 900 + DATA_MOD.len() as u64);
    // The next try, with the file readable again, copies the mod.
    let healthy = with_alpha();
    let (report, _) = run(&healthy, &d);
    assert_eq!(report.unwrap().mods, 1);
    assert!(d.file("Content/Alpha.mod").is_some());
}

#[test]
fn a_mod_that_does_not_fit_after_the_game_is_left_out_and_the_game_is_copied() {
    let s = with_alpha();
    // Room for the game and the margin, and 5,000 bytes more: the mod's 5,800 do not fit.
    let d = FakeDest::new().with_free(3_100 + SPACE_MARGIN + 5_000);
    let (report, progress) = run(&s, &d);
    let report = report.unwrap();
    assert_eq!(report.mods, 0);
    assert_eq!(report.mods_left.len(), 1);
    assert_eq!(report.mods_left[0].reason, LeftReason::NotEnoughSpace);
    assert_eq!(d.names(), ["All_PC_01.gro", "Patch_02_100_800000.gro"]);
    assert_eq!(
        progress.snapshot().bytes_total,
        3_100,
        "the bar is for what is copied"
    );
    // With room, it is copied.
    let roomy = FakeDest::new().with_free(3_100 + SPACE_MARGIN + 6_000);
    assert_eq!(run(&s, &roomy).0.unwrap().mods, 1);
}

#[test]
fn when_the_game_does_not_fit_the_message_counts_the_mods_too() {
    let s = with_alpha();
    let d = FakeDest::new().with_free(1_000);
    let (result, _) = run(&s, &d);
    let total = 3_100 + 5_000 + 700 + 40 + ALPHA_NFO.len() as u64 + DATA_MOD.len() as u64;
    assert_eq!(
        result,
        Err(ImportError::NotEnoughSpace {
            needed: total,
            free: 1_000
        })
    );
    assert!(d.created().is_empty());
}

#[test]
fn a_storage_that_fills_up_in_a_mod_leaves_that_mod_and_the_rest_out_but_keeps_the_game() {
    let mut s = with_alpha();
    s.text_file("Content/Beta.mod", DATA_MOD);
    s.file("Content/Beta/Beta.gro", 900);
    // The storage fills up while Alpha's first archive is written, which is after the game's 3,100 bytes.
    let d = FakeDest::new().full_after(3_100 + 100);
    let (report, progress) = run(&s, &d);
    let report = report.expect("the game is copied");
    assert_eq!(report.mods, 0);
    assert_eq!(report.mods_left.len(), 2);
    assert!(matches!(report.mods_left[0].reason, LeftReason::Failed(_)));
    assert_eq!(report.mods_left[1].reason, LeftReason::NotEnoughSpace);
    assert_eq!(d.names(), ["All_PC_01.gro", "Patch_02_100_800000.gro"]);
    assert!(d.parts().is_empty());
    let snap = progress.snapshot();
    assert_eq!(
        (snap.files_done, snap.bytes_done),
        (snap.files_total, snap.bytes_total)
    );
}

#[test]
fn a_cancel_in_the_middle_of_the_mods_keeps_what_is_done_and_the_next_run_goes_on() {
    let s = with_alpha();
    let cancel = Cancel::default();
    let source = CancelsAt {
        inner: &s,
        id: "Content/Alpha/z_AlphaUpdate_01.gro",
        cancel: &cancel,
    };
    let d = FakeDest::new();
    let p: Plan = plan(&source).unwrap();
    assert_eq!(
        copy_all(&source, &d, &p, &Progress::new(), &cancel),
        Err(ImportError::Cancelled)
    );
    // The game and the first archive of the mod are whole; the descriptor, which comes last, is not there.
    let have = d.names();
    assert!(have.contains(&"All_PC_01.gro".to_owned()));
    assert!(have.contains(&"Content/Alpha/Alpha.gro".to_owned()));
    assert!(!have.contains(&"Content/Alpha.mod".to_owned()));
    // The next run goes on, copying only what is missing.
    let (report, _) = run(&s, &d);
    let report = report.unwrap();
    assert_eq!(report.mods, 1);
    assert_eq!(report.resumed, 3);
    assert_eq!(d.names().len(), 7);
}

#[test]
fn the_selection_files_and_programs_are_never_written() {
    let s = with_alpha();
    let d = FakeDest::new();
    run(&s, &d).0.unwrap();
    for name in d.names() {
        let lower = name.to_lowercase();
        for never in [
            "currentmod",
            "defaultmod",
            ".dll",
            ".exe",
            "bin/",
            "profile",
        ] {
            assert!(!lower.contains(never), "{name}");
        }
    }
}
