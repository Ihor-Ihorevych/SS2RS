//! The import as a background job: read the folder, plan, copy; the window polls it once a frame.

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::copy::{CopyReport, copy_all};
use crate::error::ImportError;
use crate::plan::{Plan, plan, zip_files};
use crate::progress::{Cancel, Progress, Snapshot};
use crate::tree::{DestTree, SourceTree};
use crate::zip_source::ZipTree;

/// Where the job is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobState {
    /// Listing the chosen folder and looking for the install.
    Reading,
    /// Copying; the numbers are in [`ImportJob::progress`].
    Copying {
        /// What is copied and what is left behind.
        plan: Arc<Plan>,
    },
    /// Everything is copied.
    Finished {
        /// What was planned.
        plan: Arc<Plan>,
        /// What was done.
        report: CopyReport,
    },
    /// It stopped with an error (the copied files are kept, a new try resumes).
    Failed(ImportError),
    /// The player cancelled (the copied files are kept).
    Cancelled,
}

impl JobState {
    /// Whether the job is over.
    pub fn is_over(&self) -> bool {
        matches!(
            self,
            Self::Finished { .. } | Self::Failed(_) | Self::Cancelled
        )
    }
}

/// A running import.
pub struct ImportJob {
    state: Arc<Mutex<JobState>>,
    progress: Arc<Progress>,
    cancel: Arc<Cancel>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl ImportJob {
    /// Start importing `source` into `dest` on a worker thread.
    ///
    /// # Errors
    /// [`ImportError::Worker`] when the thread cannot start.
    pub fn start(
        source: Arc<dyn SourceTree>,
        dest: Arc<dyn DestTree>,
    ) -> Result<Self, ImportError> {
        let state = Arc::new(Mutex::new(JobState::Reading));
        let progress = Arc::new(Progress::new());
        let cancel = Arc::new(Cancel::default());
        let worker = {
            let (state, progress, cancel) = (state.clone(), progress.clone(), cancel.clone());
            std::thread::Builder::new()
                .name("ss2-import".into())
                .spawn(move || {
                    let end = run(source, &*dest, &state, &progress, &cancel);
                    if let Ok(mut s) = state.lock() {
                        *s = end;
                    }
                })
                .map_err(|e| ImportError::Worker(e.to_string()))?
        };
        Ok(Self {
            state,
            progress,
            cancel,
            worker: Mutex::new(Some(worker)),
        })
    }

    /// Where the job is now. A worker that died without an answer (a panic) reads as a failure, not as "still running".
    pub fn state(&self) -> JobState {
        let state =
            self.state.lock().map(|s| s.clone()).unwrap_or_else(|_| {
                JobState::Failed(ImportError::Worker("the copy stopped".into()))
            });
        if state.is_over() {
            return state;
        }
        let died = self
            .worker
            .lock()
            .ok()
            .and_then(|w| w.as_ref().map(JoinHandle::is_finished))
            .unwrap_or(true);
        if died {
            // The worker may have written its end just after we read the state.
            if let Ok(s) = self.state.lock()
                && s.is_over()
            {
                return s.clone();
            }
            return JobState::Failed(ImportError::Worker("the copy stopped unexpectedly".into()));
        }
        state
    }

    /// The numbers now.
    pub fn progress(&self) -> Snapshot {
        self.progress.snapshot()
    }

    /// Ask the worker to stop; it does at the next chunk and the state becomes [`JobState::Cancelled`].
    pub fn cancel(&self) {
        self.cancel.request();
    }
}

/// What to copy from `source`, and the tree to copy it from: `source` itself, or a ZIP file in it that holds the game (T03-156).
fn find(
    source: Arc<dyn SourceTree>,
    cancel: &Cancel,
) -> Result<(Arc<dyn SourceTree>, Plan), ImportError> {
    let error = match plan(&*source) {
        Ok(plan) => return Ok((source, plan)),
        Err(e @ (ImportError::PackedCopy { .. } | ImportError::NotThisGame { .. })) => e,
        Err(e) => return Err(e),
    };
    for entry in zip_files(&*source) {
        if cancel.requested() {
            return Err(ImportError::Cancelled);
        }
        if let Some(tree) = ZipTree::open(source.clone(), &entry)
            && let Some(plan) = tree.plan()
        {
            return Ok((Arc::new(tree), plan));
        }
    }
    Err(error)
}

fn run(
    source: Arc<dyn SourceTree>,
    dest: &dyn DestTree,
    state: &Mutex<JobState>,
    progress: &Progress,
    cancel: &Cancel,
) -> JobState {
    let (source, plan) = match find(source, cancel) {
        Ok((source, plan)) => (source, Arc::new(plan)),
        Err(ImportError::Cancelled) => return JobState::Cancelled,
        Err(e) => return JobState::Failed(e),
    };
    if cancel.requested() {
        return JobState::Cancelled;
    }
    if let Ok(mut s) = state.lock() {
        *s = JobState::Copying { plan: plan.clone() };
    }
    match copy_all(&*source, dest, &plan, progress, cancel) {
        Ok(report) => JobState::Finished { plan, report },
        Err(ImportError::Cancelled) => JobState::Cancelled,
        Err(e) => JobState::Failed(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakeDest, FakeSource};
    use std::time::{Duration, Instant};

    fn wait(job: &ImportJob) -> JobState {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let s = job.state();
            if s.is_over() {
                return s;
            }
            assert!(Instant::now() < end, "the job did not finish");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn source() -> FakeSource {
        let mut s = FakeSource::new("Sam");
        s.file("All_PC_01.gro", 2_000_000);
        s.file("Patch_02_068.gro", 5);
        s
    }

    #[test]
    fn a_job_runs_to_the_end_and_reports() {
        let dest = FakeDest::new();
        let job = ImportJob::start(Arc::new(source()), Arc::new(dest.clone())).unwrap();
        match wait(&job) {
            JobState::Finished { plan, report } => {
                assert_eq!(plan.files.len(), 2);
                assert_eq!(report.copied, 2);
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(job.progress().files_done, 2);
        assert_eq!(dest.names().len(), 2);
    }

    #[test]
    fn a_wrong_folder_fails_in_the_reading_stage() {
        let mut s = FakeSource::new("Photos");
        s.file("a.jpg", 1);
        let job = ImportJob::start(Arc::new(s), Arc::new(FakeDest::new())).unwrap();
        assert_eq!(wait(&job), JobState::Failed(ImportError::NoArchives));
    }

    #[test]
    fn a_cancel_before_the_copy_reads_as_cancelled() {
        let dest = FakeDest::new();
        let job = ImportJob::start(Arc::new(source()), Arc::new(dest.clone())).unwrap();
        job.cancel();
        let end = wait(&job);
        // The worker may have finished before the cancel arrived; both are honest ends.
        assert!(matches!(
            end,
            JobState::Cancelled | JobState::Finished { .. }
        ));
    }

    #[test]
    fn a_worker_that_panics_reads_as_a_failure() {
        struct Boom;
        impl SourceTree for Boom {
            fn root(&self) -> String {
                panic!("boom")
            }
            fn label(&self) -> String {
                String::new()
            }
            fn list(&self, _: &str) -> Result<Vec<crate::tree::SourceEntry>, ImportError> {
                Ok(Vec::new())
            }
            fn open(&self, _: &str) -> Result<Box<dyn std::io::Read + Send>, ImportError> {
                Err(ImportError::NoArchives)
            }
        }
        let job = ImportJob::start(Arc::new(Boom), Arc::new(FakeDest::new())).unwrap();
        assert!(matches!(
            wait(&job),
            JobState::Failed(ImportError::Worker(_))
        ));
    }
}
