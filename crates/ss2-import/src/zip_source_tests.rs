use std::io::{Cursor, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use super::*;
use crate::fake::{FakeDest, pattern};
use crate::fs::{FsDest, FsSource};
use crate::job::{ImportJob, JobState};
use crate::plan::plan;
use crate::tree::DestTree;

const ARCHIVE: &str = "All_PC_01.gro";

/// A ZIP of `files` (path, size): every second one is stored, the others are deflated.
fn packed(files: &[(&str, u64)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (i, (path, size)) in files.iter().enumerate() {
        let how = [CompressionMethod::Deflated, CompressionMethod::Stored][i % 2];
        let options = SimpleFileOptions::default().compression_method(how);
        zip.start_file(*path, options).unwrap();
        zip.write_all(&pattern(path, *size)).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn game() -> Vec<(&'static str, u64)> {
    vec![
        ("Serious Sam 2/All_PC_01.gro", 700_000),
        ("Serious Sam 2/All_PC_02.gro", 300_000),
        ("Serious Sam 2/Bin/Sam2.exe", 5_000),
        ("Serious Sam 2/Content/Renovation/Renovation.gro", 90_000),
        ("Serious Sam 2/Patch_02_068.gro", 0),
    ]
}

fn folder(files: &[(&str, &[u8])]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, bytes) in files {
        let to = dir.path().join(path);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, bytes).unwrap();
    }
    dir
}

fn import(from: &Path, dest: Arc<dyn DestTree>) -> JobState {
    let job = ImportJob::start(Arc::new(FsSource::new(from)), dest).unwrap();
    let end = Instant::now() + Duration::from_secs(20);
    while !job.state().is_over() {
        assert!(Instant::now() < end, "the job did not finish");
        std::thread::sleep(Duration::from_millis(2));
    }
    job.state()
}

/// The game comes out of the ZIP byte for byte, with its mod and without what the engine does not read.
#[test]
fn the_game_is_copied_out_of_a_zip_in_the_folder() {
    let from = folder(&[("notes.txt", b"x"), ("Serious Sam 2.ZIP", &packed(&game()))]);
    let to = tempfile::tempdir().unwrap();
    let JobState::Finished { plan, report } = import(from.path(), Arc::new(FsDest::new(to.path())))
    else {
        panic!("not finished");
    };
    assert_eq!((report.copied, report.mods), (4, 1));
    assert_eq!(plan.root_name, "Serious Sam 2");
    for (path, size) in game() {
        let name = path.strip_prefix("Serious Sam 2/").unwrap();
        let copy = std::fs::read(to.path().join(name)).ok();
        let want = path.ends_with(".gro").then(|| pattern(path, size));
        assert!(copy == want, "{name}");
    }
}

/// Files packed without a folder round them, and a ZIP that lies one folder down behind another that is not the game.
#[test]
fn the_right_zip_is_found() {
    let flat = packed(&[(ARCHIVE, 1000), ("All_PC_02.gro", 10)]);
    let photos = packed(&[("a.jpg", 10)]);
    let from = folder(&[("a.zip", &photos), ("More/game.zip", &flat)]);
    let dest = FakeDest::new();
    let end = import(from.path(), Arc::new(dest.clone()));
    assert!(matches!(end, JobState::Finished { .. }), "{end:?}");
    assert_eq!(dest.names().len(), 2);
}

/// An unpacked install beside a ZIP is the one that is copied.
#[test]
fn an_unpacked_install_wins() {
    let from = folder(&[
        (ARCHIVE, b"unpacked"),
        ("backup.zip", &packed(&[(ARCHIVE, 1000)])),
    ]);
    let to = tempfile::tempdir().unwrap();
    import(from.path(), Arc::new(FsDest::new(to.path())));
    assert_eq!(std::fs::read(to.path().join(ARCHIVE)).unwrap(), b"unpacked");
}

/// A copy that broke off goes on in the middle of a packed file.
#[test]
fn a_piece_of_an_earlier_try_is_kept() {
    let from = folder(&[("sam.zip", &packed(&game()))]);
    let to = tempfile::tempdir().unwrap();
    let whole = pattern("Serious Sam 2/All_PC_01.gro", 700_000);
    std::fs::write(
        to.path()
            .join(format!("{ARCHIVE}{}", crate::fs::PART_SUFFIX)),
        &whole[..400_000],
    )
    .unwrap();
    let JobState::Finished { report, .. } = import(from.path(), Arc::new(FsDest::new(to.path())))
    else {
        panic!("not finished");
    };
    assert_eq!(report.continued, 1);
    assert!(std::fs::read(to.path().join(ARCHIVE)).unwrap() == whole);
}

/// What cannot be read keeps the old advice: cut short, no ZIP at all, another kind of packed file.
#[test]
fn a_packed_copy_that_cannot_be_read_is_to_be_unpacked() {
    let whole = packed(&game());
    for (name, bytes) in [
        ("cut.zip", &whole[..whole.len() / 2]),
        ("empty.zip", &[][..]),
        ("text.zip", &b"not a zip"[..]),
        ("photos.zip", &packed(&[("a.jpg", 10)])[..]),
        ("sam.rar", &whole[..]),
    ] {
        let from = folder(&[(name, bytes)]);
        let dest = FakeDest::new();
        assert_eq!(
            import(from.path(), Arc::new(dest.clone())),
            JobState::Failed(ImportError::PackedCopy { name: name.into() })
        );
        assert!(dest.names().is_empty(), "{name}");
    }
}

/// An archive packed in a way that is not read here refuses the ZIP as a whole: a game with a file missing would be worse.
#[test]
fn an_archive_with_a_password_refuses_the_zip() {
    let mut bytes = packed(&[(ARCHIVE, 1000), ("b.gro", 10)]);
    // The bit that says "encrypted", in the list of files.
    let at = bytes.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
    bytes[at + 8] |= 1;
    let from = folder(&[("sam.zip", &bytes)]);
    let end = import(from.path(), Arc::new(FakeDest::new()));
    assert!(
        matches!(end, JobState::Failed(ImportError::PackedCopy { .. })),
        "{end:?}"
    );
}

/// A byte that changed in the ZIP is noticed, and the damaged file does not get its name.
#[test]
fn damage_is_noticed() {
    let mut bytes = packed(&[("x.txt", 1), (ARCHIVE, 1000)]);
    let at = bytes.len() / 2;
    bytes[at] ^= 0x40;
    let from = folder(&[("sam.zip", &bytes)]);
    let dest = FakeDest::new();
    let end = import(from.path(), Arc::new(dest.clone()));
    assert!(
        matches!(&end, JobState::Failed(ImportError::Source { file, .. }) if file == ARCHIVE),
        "{end:?}"
    );
    assert!(dest.names().is_empty());
}

/// Names that climb out of the folder are no files of the tree, and `\` parts a path as `/` does.
#[test]
fn odd_names() {
    let bytes = packed(&[
        ("../evil.gro", 5),
        ("Sam\\All_PC_01.gro", 5),
        ("Sam/../../evil.gro", 5),
        ("/Sam/All_PC_02.gro", 5),
    ]);
    let from = folder(&[("sam.zip", &bytes)]);
    let source: Arc<dyn SourceTree> = Arc::new(FsSource::new(from.path()));
    let zip = crate::plan::zip_files(&*source).remove(0);
    let tree = ZipTree::open(source.clone(), &zip).unwrap();
    let plan = plan(&tree).unwrap();
    let names: Vec<&str> = plan.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, [ARCHIVE, "All_PC_02.gro"]);
    // Without its size, which a storage may not tell, the end of the file cannot be found.
    assert!(ZipTree::open(source, &SourceEntry { size: None, ..zip }).is_none());
}

/// T03-157: the ZIP is found in the Download folder among other files, and not where discovery never looks.
#[test]
fn the_games_zip_is_found_in_a_phones_storage() {
    let zip = packed(&game());
    let other = packed(&[("photos/a.jpg", 900)]);
    let find = |files: &[(&str, &[u8])]| {
        let dir = folder(files);
        let storage: Arc<dyn SourceTree> = Arc::new(FsSource::new(dir.path()));
        find_game_zip(&storage).map(|tree| tree.label())
    };
    let found = find(&[
        ("Android/data/game.zip", &zip),
        ("Download/a.zip", &other),
        ("Download/broken.zip", b"PK"),
        ("Download/sam.zip", &zip),
        ("Documents/PC/old/sam2.zip", &zip),
    ]);
    assert_eq!(found.as_deref(), Some("sam.zip"));
    let deepest = find(&[("Documents/PC/old/sam2.zip", &zip)]);
    assert_eq!(deepest.as_deref(), Some("sam2.zip"));
    for hidden in [
        "Android/a.zip",
        "DCIM/a.zip",
        ".trash/a.zip",
        "1/2/3/4/a.zip",
    ] {
        assert_eq!(find(&[(hidden, &zip)]), None, "{hidden}");
    }
}

/// T03-158: a damaged ZIP leaves no piece: it may hold bad bytes, and the whole ZIP that replaces it would go on from them.
#[test]
fn a_damaged_zip_leaves_no_piece() {
    let whole = packed(&[("x.txt", 1), (ARCHIVE, 3 << 20)]);
    let mut bad = whole.clone();
    bad[1 << 20] ^= 0x40;
    let from = folder(&[("sam.zip", &bad)]);
    let to = tempfile::tempdir().unwrap();
    let end = import(from.path(), Arc::new(FsDest::new(to.path())));
    assert!(matches!(end, JobState::Failed(_)), "{end:?}");
    let piece = format!("{ARCHIVE}{}", crate::fs::PART_SUFFIX);
    assert!(!to.path().join(piece).exists());
}

/// T03-158: a file of the game that cannot be unpacked refuses the ZIP before 3 GB are copied, not after; any other file does not.
#[test]
fn what_would_fail_late_is_refused_at_once() {
    for (path, good) in [
        ("Content/SeriousSam2/Locales/rus/Game.tbl", false),
        ("Content/Texts/a.txt", true),
    ] {
        let mut bytes = packed(&[(ARCHIVE, 1000), (path, 10)]);
        let at = bytes.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
        bytes[at + 8] |= 1;
        let from = folder(&[("sam.zip", &bytes)]);
        let end = import(from.path(), Arc::new(FakeDest::new()));
        assert_eq!(matches!(end, JobState::Finished { .. }), good, "{end:?}");
        let refused = matches!(end, JobState::Failed(ImportError::PackedCopy { .. }));
        assert_eq!(refused, !good, "{end:?}");
    }
}

/// T03-158: a name of thousands of folders would fill the memory; it is no file of the tree.
#[test]
fn a_very_deep_name_is_left_out() {
    let deep = "a/".repeat(2_000) + "b.gro";
    let from = folder(&[("sam.zip", &packed(&[(ARCHIVE, 10), (&deep, 10)]))]);
    let source: Arc<dyn SourceTree> = Arc::new(FsSource::new(from.path()));
    let zip = crate::plan::zip_files(&*source).remove(0);
    let tree = ZipTree::open(source, &zip).unwrap();
    assert_eq!((tree.files.len(), tree.folders.len()), (1, 1));
}
