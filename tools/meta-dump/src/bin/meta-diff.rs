//! `meta-diff`: the constant and the variable bytes of two or more files (roadmap T11-003).

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Context;
use clap::Parser;
use meta_dump::diff;
use ss2_vfs::{Vfs, VfsPath, mount_install};

#[derive(Parser)]
#[command(
    name = "meta-diff",
    version,
    about = "Which bytes vary between files of one type"
)]
struct Cli {
    /// Two or more files on disk, or with --install paths inside the install.
    #[arg(required = true, num_args = 2..)]
    paths: Vec<String>,
    /// Read the paths through the VFS of this install.
    #[arg(long, value_name = "DIR")]
    install: Option<PathBuf>,
    /// Print JSON (all ranges).
    #[arg(long)]
    json: bool,
    /// Variable ranges printed for each section.
    #[arg(long, default_value_t = 16, value_name = "N")]
    runs: usize,
}

fn run(cli: &Cli) -> anyhow::Result<()> {
    let vfs = match &cli.install {
        Some(dir) => {
            Some(mount_install(dir).with_context(|| format!("cannot mount {}", dir.display()))?)
        }
        None => None,
    };
    let mut files = Vec::new();
    for path in &cli.paths {
        files.push(match &vfs {
            Some(vfs) => vfs.read(&VfsPath::new(path)?)?,
            None => std::fs::read(path).with_context(|| format!("cannot read {path}"))?,
        });
    }
    let slices: Vec<&[u8]> = files.iter().map(Vec::as_slice).collect();
    let result = diff::diff(&slices);
    if cli.json {
        println!("{}", diff::to_node(&cli.paths, &result).to_json());
    } else {
        print!("{}", diff::to_text(&cli.paths, &result, cli.runs));
    }
    Ok(())
}

fn main() -> ExitCode {
    match run(&Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("meta-diff: {e:#}");
            ExitCode::from(2)
        }
    }
}
