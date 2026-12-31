//! Copying the planned files: the resume decision, the chunked copy with progress and cancel, and the checks around it.

use std::io::{self, ErrorKind, Read, Write};

use crate::error::ImportError;
use crate::plan::{LeftMod, LeftReason, Plan, PlanFile, PlannedMod, safe_path};
use crate::progress::{Cancel, Progress};
use crate::tree::{DestTree, SourceTree};

/// The size of one read, in bytes.
pub const CHUNK: usize = 1 << 20;

/// Free space kept in reserve: the copy is refused when it would leave less than this.
pub const SPACE_MARGIN: u64 = 64 << 20;

/// How much of the end of a piece that an earlier try left is compared with the source before the copy goes on with it
/// (T03-060). More than what may be missing in the piece after a loss of power ([`crate::fs::SYNC_EVERY`]).
pub const CHECKED_TAIL: u64 = 40 << 20;

/// How many times a file is tried before the import gives up (a flaky provider or card gets a second chance).
pub const ATTEMPTS: u32 = 2;

/// What to do about a file of the plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// A finished file of the same size is there: an earlier try copied it.
    Skip,
    /// Copy it (nothing is there, or a file of another size).
    Copy,
}

/// Decide from the size of the finished file in the destination (`existing`) and the size the source announces.
/// Only a known, equal size counts as done: a source that does not know its sizes is always copied again.
pub fn decide(existing: Option<u64>, announced: Option<u64>) -> Decision {
    match (existing, announced) {
        (Some(have), Some(want)) if have == want => Decision::Skip,
        _ => Decision::Copy,
    }
}

/// What a finished copy did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CopyReport {
    /// Files copied now.
    pub copied: u64,
    /// Files that were already there from an earlier try.
    pub resumed: u64,
    /// Files of [`Self::copied`] that went on with the piece an earlier try had left.
    pub continued: u64,
    /// Bytes copied now.
    pub bytes_copied: u64,
    /// Mods whose files are all in the destination now (T03-061), copied now or there before.
    pub mods: u64,
    /// Mods that are not there and why: what the plan left out, what did not fit, what could not be copied. Never a reason to fail the
    /// copy of the game.
    pub mods_left: Vec<LeftMod>,
    /// No earlier try had left an unfinished copy or a piece when this one began (T03-150). Only a copy that began on a folder that
    /// was whole may take away what the source no longer has ([`crate::leftovers`]).
    pub clean_start: bool,
}

/// The size of what an earlier try left of `file`, when a copy can go on with it: a piece longer than the file is none
/// of its, and of a file whose size the source does not say nobody can tell.
fn kept(dest: &dyn DestTree, file: &PlanFile) -> Option<u64> {
    let size = file.size?;
    dest.part_len(&file.name)
        .filter(|kept| (1..=size).contains(kept))
}

/// The bytes that still have to be written for `files` given what `dest` holds.
fn missing_bytes(files: &[PlanFile], dest: &dyn DestTree) -> u64 {
    files
        .iter()
        .filter(|f| decide(dest.len(&f.name), f.size) == Decision::Copy)
        .filter_map(|f| Some(f.size? - kept(dest, f).unwrap_or(0)))
        .sum()
}

/// The bytes that still have to be written for the game itself (the archives and language files of `plan`) given what `dest` holds.
pub fn bytes_to_copy(plan: &Plan, dest: &dyn DestTree) -> u64 {
    missing_bytes(&plan.files, dest)
}

/// The bytes that still have to be written for the mods of `plan` given what `dest` holds.
pub fn mod_bytes_to_copy(plan: &Plan, dest: &dyn DestTree) -> u64 {
    plan.mods
        .iter()
        .map(|m| missing_bytes(&m.files, dest))
        .sum()
}

fn write_error(file: &str, error: &std::io::Error) -> ImportError {
    ImportError::Dest {
        file: file.into(),
        reason: error.to_string(),
        storage_full: error.kind() == ErrorKind::StorageFull,
    }
}

/// Whether the next `count` bytes of both are the same. A cancel ends it with "no".
fn same(a: &mut dyn Read, b: &mut dyn Read, mut count: u64, cancel: &Cancel) -> io::Result<bool> {
    let (mut left, mut right) = (vec![0u8; CHUNK], vec![0u8; CHUNK]);
    while count > 0 {
        let n = count.min(CHUNK as u64) as usize;
        a.read_exact(&mut left[..n])?;
        b.read_exact(&mut right[..n])?;
        if cancel.requested() || left[..n] != right[..n] {
            return Ok(false);
        }
        count -= n as u64;
    }
    Ok(true)
}

/// The two ends of a copy that is under way.
type Ends = (Box<dyn Read + Send>, Box<dyn Write + Send>);

/// Both ends behind the piece of `at` bytes an earlier try left of `file`, when that is how the source's file begins: its
/// first [`CHUNK`] and its last [`CHECKED_TAIL`] bytes are compared. `None` for any other piece, and when one of the two
/// cannot be read there; the copy starts over then.
fn behind_the_piece(
    source: &dyn SourceTree,
    dest: &dyn DestTree,
    file: &PlanFile,
    at: u64,
    cancel: &Cancel,
) -> Option<Ends> {
    let tail = at.saturating_sub(CHECKED_TAIL);
    let head = tail.min(CHUNK as u64);
    if head > 0 {
        let mut reader = source.open(&file.id).ok()?;
        let mut piece = dest.read_part(&file.name, 0).ok()?;
        if !same(&mut *reader, &mut *piece, head, cancel).ok()? {
            return None;
        }
    }
    let mut reader = if tail == 0 {
        source.open(&file.id).ok()?
    } else {
        source.open_at(&file.id, tail).ok()?
    };
    let mut piece = dest.read_part(&file.name, tail).ok()?;
    if !same(&mut *reader, &mut *piece, at - tail, cancel).ok()? {
        return None;
    }
    drop(piece);
    Some((reader, dest.append(&file.name).ok()?))
}

/// Whether a read failed because the packed file is damaged (T03-158). That is noticed late, at the latest by the check sum at the end:
/// what was read before may be bad already, and the next try must not go on from it.
fn is_damage(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::InvalidData | ErrorKind::InvalidInput | ErrorKind::UnexpectedEof
    )
}

/// What one try at a file counted.
#[derive(Clone, Copy, Debug, Default)]
struct Counted {
    /// Bytes that were there from an earlier try.
    kept: u64,
    /// Bytes written now.
    written: u64,
}

/// One try at one file, which goes on with what an earlier one left. On success the file is complete in the destination.
fn copy_one(
    source: &dyn SourceTree,
    dest: &dyn DestTree,
    file: &PlanFile,
    progress: &Progress,
    cancel: &Cancel,
    counted: &mut Counted,
) -> Result<(), ImportError> {
    let going_on = kept(dest, file)
        .and_then(|at| Some((at, behind_the_piece(source, dest, file, at, cancel)?)));
    if cancel.requested() {
        // Before an unfinished piece is replaced by an empty one.
        return Err(ImportError::Cancelled);
    }
    let (mut reader, mut writer) = match going_on {
        Some((at, ends)) => {
            counted.kept = at;
            progress.add_kept(at);
            ends
        }
        None => (
            source.open(&file.id)?,
            dest.create(&file.name)
                .map_err(|e| write_error(&file.name, &e))?,
        ),
    };
    let mut buffer = vec![0u8; CHUNK];
    loop {
        if cancel.requested() {
            return Err(ImportError::Cancelled);
        }
        let n = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => {
                if is_damage(&e) {
                    drop(writer);
                    dest.abandon(&file.name);
                }
                return Err(ImportError::Source {
                    file: file.name.clone(),
                    reason: e.to_string(),
                });
            }
        };
        writer
            .write_all(&buffer[..n])
            .map_err(|e| write_error(&file.name, &e))?;
        counted.written += n as u64;
        progress.add_bytes(n as u64);
    }
    writer.flush().map_err(|e| write_error(&file.name, &e))?;
    drop(writer);
    let total = counted.kept + counted.written;
    if let Some(expected) = file.size
        && expected != total
    {
        return Err(ImportError::SizeMismatch {
            file: file.name.clone(),
            expected,
            got: total,
        });
    }
    dest.commit(&file.name)
        .map_err(|e| write_error(&file.name, &e))
}

/// Copy `files` that are not already complete in `dest`, adding what was done to `report`. A file that fails twice stops it.
fn copy_files(
    source: &dyn SourceTree,
    dest: &dyn DestTree,
    files: &[PlanFile],
    progress: &Progress,
    cancel: &Cancel,
    report: &mut CopyReport,
) -> Result<(), ImportError> {
    for file in files {
        if cancel.requested() {
            return Err(ImportError::Cancelled);
        }
        progress.set_current(&file.name);
        if decide(dest.len(&file.name), file.size) == Decision::Skip {
            progress.file_resumed(file.size.unwrap_or(0));
            report.resumed += 1;
            continue;
        }
        let mut attempt = 1;
        loop {
            let mut counted = Counted::default();
            match copy_one(source, dest, file, progress, cancel, &mut counted) {
                Ok(()) => {
                    progress.file_done();
                    report.copied += 1;
                    report.continued += u64::from(counted.kept > 0);
                    report.bytes_copied += counted.written;
                    break;
                }
                Err(error) => {
                    // What was read is good: a stop and a source that failed leave it for the next try. Where writing
                    // failed, or the size does not fit, the piece is worth nothing.
                    let good = matches!(error, ImportError::Cancelled | ImportError::Source { .. });
                    if good && file.size.is_some() {
                        report.bytes_copied += counted.written;
                    } else {
                        dest.abandon(&file.name);
                    }
                    progress.sub_bytes(counted.kept + counted.written);
                    // A cancel, a full storage and a file the source cannot even list again are not worth a second go.
                    let worth_retrying = !matches!(
                        error,
                        ImportError::Cancelled
                            | ImportError::NotEnoughSpace { .. }
                            | ImportError::UnsafeName(_)
                            | ImportError::Dest {
                                storage_full: true,
                                ..
                            }
                    );
                    if attempt >= ATTEMPTS || !worth_retrying {
                        return Err(error);
                    }
                    attempt += 1;
                }
            }
        }
    }
    Ok(())
}

/// Whether `error` says the storage is full.
fn storage_is_full(error: &ImportError) -> bool {
    matches!(
        error,
        ImportError::Dest {
            storage_full: true,
            ..
        } | ImportError::NotEnoughSpace { .. }
    )
}

/// The mods of `plan` that can be copied: a mod with a name that could leave the destination is left out, and a mod that does not fit
/// into `room` bytes (after the ones before it) is left out too. `room` `None`: the free space is not known, everything fits.
fn mods_to_copy<'a>(
    plan: &'a Plan,
    dest: &dyn DestTree,
    mut room: Option<u64>,
    report: &mut CopyReport,
) -> Vec<&'a PlannedMod> {
    let mut chosen = Vec::new();
    for planned in &plan.mods {
        let left = |reason| LeftMod {
            id: planned.id.clone(),
            reason,
        };
        if planned.files.iter().any(|f| !safe_path(&f.name)) {
            report.mods_left.push(left(LeftReason::UnsafeName));
            continue;
        }
        let needed = missing_bytes(&planned.files, dest);
        match room {
            Some(have) if needed > have => report.mods_left.push(left(LeftReason::NotEnoughSpace)),
            _ => {
                room = room.map(|have| have - needed);
                chosen.push(planned);
            }
        }
    }
    chosen
}

/// Copy every file of `plan` that is not already complete in `dest`, reporting to `progress` and stopping at the next
/// chunk when `cancel` is set. A file is written under a temporary name and appears under its own only when whole, so a
/// stop at any moment (cancel, error, a killed app) leaves only whole files and at most one unfinished piece, which the
/// next try goes on with (T03-060).
///
/// The game itself (the archives and language files) comes first and is what the copy is for. The mods (T03-061) come after it and
/// can never fail it: a mod that does not fit the storage after the game is left out, and a mod one of whose files cannot be
/// copied is taken away again whole (the engine mounts a mod whole or not at all) and named in [`CopyReport::mods_left`]. Only a
/// cancel stops the copy in the middle of the mods, and it keeps what is done like anywhere else.
///
/// # Errors
/// [`ImportError::NotEnoughSpace`] before anything is written (for the game; `needed` then counts the mods too, so that the player
/// frees what everything takes); [`ImportError::Cancelled`]; otherwise the first file of the game that failed twice.
pub fn copy_all(
    source: &dyn SourceTree,
    dest: &dyn DestTree,
    plan: &Plan,
    progress: &Progress,
    cancel: &Cancel,
) -> Result<CopyReport, ImportError> {
    if let Some(bad) = plan.files.iter().find(|f| !safe_path(&f.name)) {
        return Err(ImportError::UnsafeName(bad.name.clone()));
    }
    let clean_start = !dest.unfinished();
    let needed = bytes_to_copy(plan, dest);
    let free = dest.free_space();
    if let Some(free) = free
        && free < needed.saturating_add(SPACE_MARGIN)
    {
        let needed = needed.saturating_add(mod_bytes_to_copy(plan, dest));
        return Err(ImportError::NotEnoughSpace { needed, free });
    }
    let mut report = CopyReport {
        mods_left: plan.mods_left.clone(),
        clean_start,
        ..CopyReport::default()
    };
    let room = free.map(|free| free.saturating_sub(needed.saturating_add(SPACE_MARGIN)));
    let mods = mods_to_copy(plan, dest, room, &mut report);
    progress.set_total(
        (plan.files.len() + mods.iter().map(|m| m.files.len()).sum::<usize>()) as u64,
        plan.base_bytes() + mods.iter().map(|m| m.total_bytes()).sum::<u64>(),
    );
    copy_files(source, dest, &plan.files, progress, cancel, &mut report)?;
    let mut full = false;
    for planned in mods {
        let left = |reason| LeftMod {
            id: planned.id.clone(),
            reason,
        };
        if full {
            // The storage ran out in the mod before: the rest would only fail the same way.
            progress.forget(planned.files.len() as u64, planned.total_bytes(), 0, 0);
            report.mods_left.push(left(LeftReason::NotEnoughSpace));
            continue;
        }
        let before = progress.snapshot();
        let mut done = CopyReport::default();
        match copy_files(source, dest, &planned.files, progress, cancel, &mut done) {
            Ok(()) => {
                report.copied += done.copied;
                report.resumed += done.resumed;
                report.continued += done.continued;
                report.bytes_copied += done.bytes_copied;
                report.mods += 1;
            }
            Err(ImportError::Cancelled) => return Err(ImportError::Cancelled),
            Err(error) => {
                full = storage_is_full(&error);
                for file in &planned.files {
                    dest.remove(&file.name);
                }
                let now = progress.snapshot();
                progress.forget(
                    planned.files.len() as u64,
                    planned.total_bytes(),
                    now.files_done.saturating_sub(before.files_done),
                    now.bytes_done.saturating_sub(before.bytes_done),
                );
                report.bytes_copied += done.bytes_copied;
                report
                    .mods_left
                    .push(left(LeftReason::Failed(error.message())));
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakeDest, FakeSource, pattern};
    use crate::plan::plan;

    fn source() -> FakeSource {
        let mut s = FakeSource::new("Serious Sam 2");
        s.file("All_PC_01.gro", 3_000_000);
        s.file("Movies_PC_01.gro", 2_500_000);
        s.file("Patch_02_100_800000.gro", 10);
        s.file("Bin/Engine.dll", 40);
        s
    }

    fn run(s: &FakeSource, d: &FakeDest) -> (Result<CopyReport, ImportError>, Progress) {
        let p = plan(s).unwrap();
        let progress = Progress::new();
        let r = copy_all(s, d, &p, &progress, &Cancel::default());
        (r, progress)
    }

    #[test]
    fn every_archive_is_copied_byte_for_byte_and_the_rest_is_not() {
        let (s, d) = (source(), FakeDest::new());
        let (report, progress) = run(&s, &d);
        let report = report.unwrap();
        assert_eq!(report.copied, 3);
        assert_eq!(report.resumed, 0);
        assert_eq!(report.bytes_copied, 5_500_010);
        assert_eq!(
            d.file("All_PC_01.gro").unwrap(),
            pattern("All_PC_01.gro", 3_000_000)
        );
        assert_eq!(
            d.file("Patch_02_100_800000.gro").unwrap(),
            pattern("Patch_02_100_800000.gro", 10)
        );
        assert_eq!(d.names().len(), 3);
        assert!(d.parts().is_empty());
        let snap = progress.snapshot();
        assert_eq!((snap.files_done, snap.files_total), (3, 3));
        assert_eq!((snap.bytes_done, snap.bytes_total), (5_500_010, 5_500_010));
        assert_eq!(snap.fraction(), 1.0);
    }

    #[test]
    fn the_decision_skips_only_a_known_equal_size() {
        assert_eq!(decide(Some(5), Some(5)), Decision::Skip);
        assert_eq!(decide(Some(5), Some(6)), Decision::Copy);
        assert_eq!(decide(None, Some(5)), Decision::Copy);
        assert_eq!(decide(Some(5), None), Decision::Copy);
        assert_eq!(decide(Some(0), Some(0)), Decision::Skip);
    }

    /// A Russian edition's loose language files, made up, beside the archives of `source()`.
    fn edition() -> FakeSource {
        let mut s = source();
        s.file("Content/SeriousSam2/Locales/rus/Game.tbl", 4_000);
        s.file(
            "Content/SeriousSam2/Locales/rus/Content/SeriousSam2/Sounds/a.wav",
            9_000,
        );
        s.file("Content/SeriousSam2/Movies/Ntsc/m.ogv", 20_000);
        s.file("Content/SeriousSam2/Levels/a/a.wld", 77);
        s
    }

    const LOOSE: [&str; 3] = [
        "Content/SeriousSam2/Locales/rus/Content/SeriousSam2/Sounds/a.wav",
        "Content/SeriousSam2/Locales/rus/Game.tbl",
        "Content/SeriousSam2/Movies/Ntsc/m.ogv",
    ];

    /// T10-197: the language files are copied under their paths, byte for byte, with the archives, and counted in the progress.
    #[test]
    fn the_language_files_are_copied_with_the_archives_and_counted() {
        let (s, d) = (edition(), FakeDest::new());
        let (report, progress) = run(&s, &d);
        let report = report.unwrap();
        assert_eq!(report.copied, 6);
        assert_eq!(report.bytes_copied, 5_500_010 + 33_000);
        for name in LOOSE {
            let leaf = name.rsplit('/').next().unwrap();
            let size = d.file(name).unwrap().len() as u64;
            assert_eq!(d.file(name).unwrap(), pattern(leaf, size), "{name}");
        }
        assert!(
            d.file("Content/SeriousSam2/Levels/a/a.wld").is_none(),
            "what makes a level is not copied"
        );
        assert_eq!(d.names().len(), 6);
        let snap = progress.snapshot();
        assert_eq!((snap.files_done, snap.files_total), (6, 6));
        assert_eq!((snap.bytes_done, snap.bytes_total), (5_533_010, 5_533_010));
    }

    /// T10-197: a player who imported only the archives before chooses the folder again and gets the language files; the
    /// gigabytes are not copied again (a finished file of the right size is skipped, as for any second run).
    #[test]
    fn a_copy_of_only_the_archives_gets_the_language_files_without_copying_the_archives_again() {
        let s = edition();
        let d = FakeDest::new()
            .with_file("All_PC_01.gro", pattern("All_PC_01.gro", 3_000_000))
            .with_file("Movies_PC_01.gro", pattern("Movies_PC_01.gro", 2_500_000))
            .with_file(
                "Patch_02_100_800000.gro",
                pattern("Patch_02_100_800000.gro", 10),
            );
        let (report, progress) = run(&s, &d);
        let report = report.unwrap();
        assert_eq!((report.copied, report.resumed), (3, 3));
        assert_eq!(
            report.bytes_copied, 33_000,
            "only the language files were read"
        );
        assert_eq!(d.created(), LOOSE.map(String::from));
        assert_eq!(progress.snapshot().bytes_done, 5_533_010);
        // Space is asked for the missing files only.
        let tight = FakeDest::new()
            .with_free(33_000 + SPACE_MARGIN)
            .with_file("All_PC_01.gro", pattern("All_PC_01.gro", 3_000_000))
            .with_file("Movies_PC_01.gro", pattern("Movies_PC_01.gro", 2_500_000))
            .with_file(
                "Patch_02_100_800000.gro",
                pattern("Patch_02_100_800000.gro", 10),
            );
        assert!(run(&s, &tight).0.is_ok());
    }

    /// T10-197: a language file copied half-way is gone on with (its piece is checked against the source), and a finished one of
    /// another size is copied again.
    #[test]
    fn an_interrupted_language_file_continues_and_a_wrong_sized_one_is_copied_again() {
        let s = edition();
        let tbl = LOOSE[1];
        let whole = pattern("Game.tbl", 4_000);
        let d = FakeDest::new()
            .with_part(tbl, whole[..1_500].to_vec())
            .with_file(LOOSE[0], vec![9; 3])
            .with_file(LOOSE[2], pattern("m.ogv", 20_000));
        let (report, _) = run(&s, &d);
        let report = report.unwrap();
        assert_eq!(report.continued, 1);
        assert_eq!(d.appended(), [tbl.to_owned()]);
        assert_eq!(d.file(tbl).unwrap(), whole);
        assert_eq!(
            d.file(LOOSE[0]).unwrap(),
            pattern("a.wav", 9_000),
            "the short one was written again"
        );
        assert!(d.parts().is_empty());
        // A piece that is not the beginning of the source's file starts over.
        let wrong = FakeDest::new().with_part(tbl, vec![1; 1_500]);
        let (report, _) = run(&s, &wrong);
        assert_eq!(report.unwrap().continued, 0);
        assert_eq!(wrong.file(tbl).unwrap(), whole);
    }

    /// T10-197: a plan that names a file outside the destination is refused before anything is written.
    #[test]
    fn a_plan_with_a_name_that_climbs_out_is_refused_whole() {
        let s = edition();
        let p = plan(&s).unwrap();
        for bad in [
            "../x.tbl",
            "Content/../../x.tbl",
            "/x.tbl",
            "C:/x.tbl",
            "a\\..\\x.tbl",
        ] {
            let mut evil = p.clone();
            evil.files[4].name = bad.into();
            let d = FakeDest::new();
            assert_eq!(
                copy_all(&s, &d, &evil, &Progress::new(), &Cancel::default()),
                Err(ImportError::UnsafeName(bad.into())),
                "{bad}"
            );
            assert!(d.created().is_empty(), "nothing is written first");
        }
    }

    #[test]
    fn a_second_run_copies_nothing() {
        let (s, d) = (source(), FakeDest::new());
        run(&s, &d).0.unwrap();
        let before = d.created().len();
        let (report, progress) = run(&s, &d);
        let report = report.unwrap();
        assert_eq!((report.copied, report.resumed), (0, 3));
        assert_eq!(d.created().len(), before, "no file is written again");
        let snap = progress.snapshot();
        assert_eq!(
            (snap.files_done, snap.files_resumed, snap.bytes_done),
            (3, 3, 5_500_010)
        );
    }

    #[test]
    fn files_of_the_wrong_size_and_foreign_pieces_are_written_again() {
        let s = source();
        let d = FakeDest::new()
            .with_file("All_PC_01.gro", vec![1; 10])
            .with_part("Movies_PC_01.gro", vec![2; 100])
            .with_file(
                "Patch_02_100_800000.gro",
                pattern("Patch_02_100_800000.gro", 10),
            );
        let (report, _) = run(&s, &d);
        let report = report.unwrap();
        assert_eq!((report.copied, report.resumed), (2, 1));
        assert_eq!(
            d.file("All_PC_01.gro").unwrap(),
            pattern("All_PC_01.gro", 3_000_000)
        );
        assert_eq!(
            d.file("Movies_PC_01.gro").unwrap(),
            pattern("Movies_PC_01.gro", 2_500_000)
        );
        assert!(d.parts().is_empty());
    }

    #[test]
    fn a_cancel_stops_cleanly_and_the_next_run_continues() {
        let (s, d) = (source(), FakeDest::new());
        let p = plan(&s).unwrap();
        let cancel = Cancel::default();
        cancel.request();
        assert_eq!(
            copy_all(&s, &d, &p, &Progress::new(), &cancel),
            Err(ImportError::Cancelled)
        );
        assert!(d.names().is_empty());
        let (report, _) = run(&s, &d);
        assert_eq!(report.unwrap().copied, 3);
    }

    #[test]
    fn a_failure_in_the_middle_keeps_the_finished_files_and_the_next_run_resumes() {
        let mut s = source();
        s.fail_reading("Movies_PC_01.gro", 1_000_000);
        let d = FakeDest::new();
        let (result, progress) = run(&s, &d);
        assert!(
            matches!(result, Err(ImportError::Source { ref file, .. }) if file == "Movies_PC_01.gro")
        );
        // Sorted by name: All_PC_01 is whole, Movies is not, Patch was never reached.
        assert_eq!(d.names(), ["All_PC_01.gro"]);
        assert_eq!(
            d.part("Movies_PC_01.gro").unwrap(),
            pattern("Movies_PC_01.gro", 1_000_000),
            "what was read is kept"
        );
        assert_eq!(
            progress.snapshot().bytes_done,
            3_000_000,
            "a failed try's bytes are taken back"
        );
        let healthy = source();
        let (report, progress) = run(&healthy, &d);
        let report = report.unwrap();
        assert_eq!((report.copied, report.resumed, report.continued), (2, 1, 1));
        assert_eq!(report.bytes_copied, 1_500_010);
        assert_eq!(progress.snapshot().bytes_done, 5_500_010);
        assert_eq!(
            d.file("Movies_PC_01.gro").unwrap(),
            pattern("Movies_PC_01.gro", 2_500_000)
        );
        assert!(d.parts().is_empty());
    }

    #[test]
    fn the_second_try_goes_on_where_the_first_stopped() {
        let mut s = source();
        s.fail_reading("Movies_PC_01.gro", 1_000_000);
        let d = FakeDest::new();
        assert!(run(&s, &d).0.is_err());
        assert_eq!(d.created(), ["All_PC_01.gro", "Movies_PC_01.gro"]);
        assert_eq!(d.appended(), ["Movies_PC_01.gro"]);
    }

    /// Whatever cannot be gone on with is copied from the start, and comes out right.
    #[test]
    fn a_piece_that_does_not_fit_is_written_again() {
        let whole = pattern("Movies_PC_01.gro", 2_500_000);
        let mut other_end = whole[..900_000].to_vec();
        *other_end.last_mut().unwrap() ^= 1;
        let mut other_start = whole[..900_000].to_vec();
        other_start[0] ^= 1;
        let mut too_long = whole.clone();
        too_long.push(0);
        for piece in [other_end, other_start, too_long, Vec::new()] {
            let s = source();
            let d = FakeDest::new().with_part("Movies_PC_01.gro", piece);
            let report = run(&s, &d).0.unwrap();
            assert_eq!((report.copied, report.continued), (3, 0));
            assert!(d.appended().is_empty());
            assert!(d.file("Movies_PC_01.gro").unwrap() == whole);
        }
    }

    /// Of a big piece only its start and its end are compared, and the source is opened inside the file.
    #[test]
    fn a_big_piece_is_compared_at_both_ends() {
        let size = CHECKED_TAIL + 6_000_000;
        let whole = pattern("All_PC_01.gro", size);
        let piece = &whole[..(CHECKED_TAIL + 3_000_000) as usize];
        let mut s = FakeSource::new("x");
        s.file("All_PC_01.gro", size);
        let run_with = |s: &FakeSource, piece: Vec<u8>| {
            let d = FakeDest::new().with_part("All_PC_01.gro", piece);
            let report = run(s, &d).0.unwrap();
            assert!(d.file("All_PC_01.gro").unwrap() == whole);
            report.continued
        };
        assert_eq!(run_with(&s, piece.to_vec()), 1);
        for wrong in [0, 3_000_000, piece.len() - 1] {
            let mut piece = piece.to_vec();
            piece[wrong] ^= 1;
            assert_eq!(run_with(&s, piece), 0, "wrong at {wrong}");
        }
        // A source that cannot jump is read from the start.
        s.fail_opening_inside("All_PC_01.gro");
        assert_eq!(run_with(&s, piece.to_vec()), 0);
    }

    /// The app was closed between the last byte and the rename.
    #[test]
    fn a_whole_piece_only_gets_its_name() {
        let s = source();
        let d = FakeDest::new().with_part("All_PC_01.gro", pattern("All_PC_01.gro", 3_000_000));
        let report = run(&s, &d).0.unwrap();
        assert_eq!((report.copied, report.continued), (3, 1));
        assert_eq!(report.bytes_copied, 2_500_010);
        assert_eq!(d.names().len(), 3);
    }

    /// The player cancels while the piece is being compared: it is still there afterwards.
    #[test]
    fn a_cancel_during_the_comparison_keeps_the_piece() {
        struct CancelledOnOpen(FakeSource, std::sync::Arc<Cancel>);
        impl SourceTree for CancelledOnOpen {
            fn root(&self) -> String {
                self.0.root()
            }
            fn label(&self) -> String {
                self.0.label()
            }
            fn list(&self, dir: &str) -> Result<Vec<crate::tree::SourceEntry>, ImportError> {
                self.0.list(dir)
            }
            fn open(&self, id: &str) -> Result<Box<dyn Read + Send>, ImportError> {
                self.1.request();
                self.0.open(id)
            }
        }
        let cancel = std::sync::Arc::new(Cancel::default());
        let s = CancelledOnOpen(source(), cancel.clone());
        let piece = pattern("All_PC_01.gro", 2_000_000);
        let d = FakeDest::new().with_part("All_PC_01.gro", piece.clone());
        let p = plan(&s).unwrap();
        let progress = Progress::new();
        assert_eq!(
            copy_all(&s, &d, &p, &progress, &cancel),
            Err(ImportError::Cancelled)
        );
        assert!(d.part("All_PC_01.gro").unwrap() == piece);
        assert!(d.created().is_empty());
        assert_eq!(progress.snapshot().bytes_done, 0);
    }

    /// Without the size nobody can tell whether the piece belongs to this file.
    #[test]
    fn a_piece_of_a_file_of_unknown_size_is_not_kept() {
        let mut s = source();
        s.fail_reading("Movies_PC_01.gro", 1_000_000);
        let mut p = plan(&s).unwrap();
        for file in &mut p.files {
            file.size = None;
        }
        let d = FakeDest::new();
        assert!(copy_all(&s, &d, &p, &Progress::new(), &Cancel::default()).is_err());
        assert!(d.parts().is_empty() && d.appended().is_empty());
    }

    #[test]
    fn a_kept_piece_needs_no_space_again() {
        let s = source();
        let d = FakeDest::new()
            .with_part("All_PC_01.gro", pattern("All_PC_01.gro", 2_000_000))
            .with_free(SPACE_MARGIN + 3_500_010);
        let p = plan(&s).unwrap();
        assert_eq!(bytes_to_copy(&p, &d), 3_500_010);
        assert!(copy_all(&s, &d, &p, &Progress::new(), &Cancel::default()).is_ok());
    }

    #[test]
    fn a_file_is_tried_twice() {
        let mut s = source();
        s.fail_opening("Patch_02_100_800000.gro");
        let d = FakeDest::new();
        let (result, _) = run(&s, &d);
        assert!(matches!(result, Err(ImportError::Source { .. })));
        assert_eq!(ATTEMPTS, 2);
    }

    #[test]
    fn a_full_storage_stops_at_once_with_its_own_message() {
        let s = source();
        let d = FakeDest::new().full_after(3_500_000);
        let (result, _) = run(&s, &d);
        match result {
            Err(ImportError::Dest {
                file,
                storage_full: true,
                ..
            }) => assert_eq!(file, "Movies_PC_01.gro"),
            other => panic!("{other:?}"),
        }
        assert_eq!(d.created().len(), 2, "no second try on a full storage");
        assert_eq!(d.names(), ["All_PC_01.gro"]);
    }

    #[test]
    fn too_little_free_space_is_refused_before_anything_is_written() {
        let s = source();
        let need = 5_500_010;
        let d = FakeDest::new().with_free(need + SPACE_MARGIN - 1);
        let (result, _) = run(&s, &d);
        assert_eq!(
            result,
            Err(ImportError::NotEnoughSpace {
                needed: need,
                free: need + SPACE_MARGIN - 1
            })
        );
        assert!(d.created().is_empty());
        let enough = FakeDest::new().with_free(need + SPACE_MARGIN);
        assert!(run(&s, &enough).0.is_ok());
    }

    #[test]
    fn space_already_used_by_finished_files_is_not_needed_again() {
        let s = source();
        let d = FakeDest::new()
            .with_file("All_PC_01.gro", pattern("All_PC_01.gro", 3_000_000))
            .with_file("Movies_PC_01.gro", pattern("Movies_PC_01.gro", 2_500_000))
            .with_free(SPACE_MARGIN + 10);
        let p = plan(&s).unwrap();
        assert_eq!(bytes_to_copy(&p, &d), 10);
        assert!(copy_all(&s, &d, &p, &Progress::new(), &Cancel::default()).is_ok());
    }

    #[test]
    fn a_source_that_ends_early_or_lies_about_its_size_is_caught() {
        let mut s = source();
        s.announce("Patch_02_100_800000.gro", 11);
        let d = FakeDest::new();
        let (result, _) = run(&s, &d);
        assert_eq!(
            result,
            Err(ImportError::SizeMismatch {
                file: "Patch_02_100_800000.gro".into(),
                expected: 11,
                got: 10
            })
        );
        assert!(d.file("Patch_02_100_800000.gro").is_none());
    }

    #[test]
    fn a_failing_rename_is_reported_as_a_write_error() {
        let s = source();
        let d = FakeDest::new().fail_commit("Movies_PC_01.gro");
        let (result, _) = run(&s, &d);
        assert!(
            matches!(result, Err(ImportError::Dest { storage_full: false, ref file, .. }) if file == "Movies_PC_01.gro")
        );
        assert!(d.parts().is_empty());
    }

    #[test]
    fn hostile_names_never_reach_the_destination() {
        let mut s = FakeSource::new("x");
        s.file("All_PC_01.gro", 1);
        let p = Plan {
            root_name: "x".into(),
            files: vec![PlanFile {
                id: "All_PC_01.gro".into(),
                name: "../evil.gro".into(),
                size: Some(1),
            }],
            ..Plan::default()
        };
        let d = FakeDest::new();
        assert_eq!(
            copy_all(&s, &d, &p, &Progress::new(), &Cancel::default()),
            Err(ImportError::UnsafeName("../evil.gro".into()))
        );
        assert!(d.created().is_empty());
    }
}
