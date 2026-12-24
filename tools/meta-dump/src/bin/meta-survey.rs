//! `meta-survey`: the chunk tags of all CTSEMETA files of a folder or an install (roadmap
//! T11-003).

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context;
use clap::Parser;
use meta_dump::survey::Survey;
use ss2_vfs::{DirectoryVfs, EntryKind, Vfs, VfsPath, mount_install};

#[derive(Parser)]
#[command(
    name = "meta-survey",
    version,
    about = "Histogram of CTSEMETA chunk tags"
)]
struct Cli {
    /// A folder on disk, or with --install a folder inside the install (all of it by default).
    folder: Option<String>,
    /// Read through the VFS of this install; the newest patch wins.
    #[arg(long, value_name = "DIR")]
    install: Option<PathBuf>,
    /// Only files with this extension (`ep`, `tex`, …).
    #[arg(long, value_name = "EXT")]
    ext: Option<String>,
    /// Print JSON.
    #[arg(long)]
    json: bool,
}

fn run(cli: &Cli) -> anyhow::Result<()> {
    let folder = cli.folder.as_deref().unwrap_or("");
    let (vfs, root): (Box<dyn Vfs>, VfsPath) = match &cli.install {
        Some(dir) => {
            let vfs =
                mount_install(dir).with_context(|| format!("cannot mount {}", dir.display()))?;
            let root = match folder.trim_matches(['/', '\\']) {
                "" => VfsPath::root(),
                f => VfsPath::new(f)?,
            };
            (Box::new(vfs), root)
        }
        None => {
            anyhow::ensure!(!folder.is_empty(), "give a folder or --install DIR");
            (Box::new(DirectoryVfs::new(folder)?), VfsPath::root())
        }
    };
    let mut survey = Survey::default();
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        for child in vfs.list(&dir)? {
            let path = dir.join(&child.name)?;
            if child.kind == EntryKind::Dir {
                stack.push(path);
                continue;
            }
            let ext = path.extension().unwrap_or("").to_ascii_lowercase();
            if cli
                .ext
                .as_ref()
                .is_none_or(|e| e.eq_ignore_ascii_case(&ext))
            {
                let data = vfs
                    .read(&path)
                    .with_context(|| format!("cannot read {}", path.as_str()))?;
                survey.add(&ext, &data);
            }
        }
    }
    if cli.json {
        println!("{}", survey.to_node().to_json());
    } else {
        print!("{}", survey.to_text());
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(&Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("meta-survey: {e:#}");
            ExitCode::from(2)
        }
    }
}
