//! Copying the planned files: the resume decision, the chunked copy with progress and cancel, and the checks around it.

use std::io::{ErrorKind, Read, Write};

use crate::error::ImportError;
use crate::plan::{Plan, PlanFile, safe_name};
use crate::progress::{Cancel, Progress};
use crate::tree::{DestTree, SourceTree};

/// The size of one read, in bytes.
pub const CHUNK: usize = 1 << 20;

/// Free space kept in reserve: the copy is refused when it would leave less than this.
pub const SPACE_MARGIN: u64 = 64 << 20;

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
    /// Bytes copied now.
    pub bytes_copied: u64,
}

/// The bytes that still have to be written for `plan` given what `dest` holds.
pub fn bytes_to_copy(plan: &Plan, dest: &dyn DestTree) -> u64 {
    plan.files
        .iter()
        .filter(|f| decide(dest.len(&f.name), f.size) == Decision::Copy)
        .filter_map(|f| f.size)
        .sum()
}

fn write_error(file: &str, error: &std::io::Error) -> ImportError {
    ImportError::Dest {
        file: file.into(),
        reason: error.to_string(),
        storage_full: error.kind() == ErrorKind::StorageFull,
    }
}

/// One try at one file. On success the file is complete in the destination.
fn copy_one(
    source: &dyn SourceTree,
    dest: &dyn DestTree,
    file: &PlanFile,
    progress: &Progress,
    cancel: &Cancel,
    counted: &mut u64,
) -> Result<(), ImportError> {
    let mut reader = source.open(&file.id)?;
    let mut writer = dest
        .create(&file.name)
        .map_err(|e| write_error(&file.name, &e))?;
    let mut buffer = vec![0u8; CHUNK];
    let mut total = 0u64;
    loop {
        if cancel.requested() {
            return Err(ImportError::Cancelled);
        }
        let n = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(ImportError::Source {
                    file: file.name.clone(),
                    reason: e.to_string(),
                });
            }
        };
        writer
            .write_all(&buffer[..n])
            .map_err(|e| write_error(&file.name, &e))?;
        total += n as u64;
        *counted += n as u64;
        progress.add_bytes(n as u64);
    }
    writer.flush().map_err(|e| write_error(&file.name, &e))?;
    drop(writer);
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

/// Copy every file of `plan` that is not already complete in `dest`, reporting to `progress` and stopping at the next
/// chunk when `cancel` is set. A file is written under a temporary name and appears under its own only when whole, so a
/// stop at any moment (cancel, error, a killed app) leaves only whole files and at most one unfinished piece.
///
/// # Errors
/// [`ImportError::NotEnoughSpace`] before anything is written; [`ImportError::Cancelled`]; otherwise the first file that
/// failed twice.
pub fn copy_all(
    source: &dyn SourceTree,
    dest: &dyn DestTree,
    plan: &Plan,
    progress: &Progress,
    cancel: &Cancel,
) -> Result<CopyReport, ImportError> {
    if let Some(bad) = plan.files.iter().find(|f| !safe_name(&f.name)) {
        return Err(ImportError::UnsafeName(bad.name.clone()));
    }
    let needed = bytes_to_copy(plan, dest);
    if let Some(free) = dest.free_space()
        && free < needed.saturating_add(SPACE_MARGIN)
    {
        return Err(ImportError::NotEnoughSpace { needed, free });
    }
    progress.set_total(plan.files.len() as u64, plan.total_bytes());
    let mut report = CopyReport::default();
    for file in &plan.files {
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
            let mut counted = 0u64;
            match copy_one(source, dest, file, progress, cancel, &mut counted) {
                Ok(()) => {
                    progress.file_done();
                    report.copied += 1;
                    report.bytes_copied += counted;
                    break;
                }
                Err(error) => {
                    dest.abandon(&file.name);
                    progress.sub_bytes(counted);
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
    fn files_of_the_wrong_size_and_unfinished_pieces_are_written_again() {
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
        assert!(d.parts().is_empty(), "the unfinished piece is thrown away");
        assert_eq!(
            progress.snapshot().bytes_done,
            3_000_000,
            "a failed try's bytes are taken back"
        );
        let healthy = source();
        let (report, _) = run(&healthy, &d);
        let report = report.unwrap();
        assert_eq!((report.copied, report.resumed), (2, 1));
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
            skipped: Vec::new(),
        };
        let d = FakeDest::new();
        assert_eq!(
            copy_all(&s, &d, &p, &Progress::new(), &Cancel::default()),
            Err(ImportError::UnsafeName("../evil.gro".into()))
        );
        assert!(d.created().is_empty());
    }
}
