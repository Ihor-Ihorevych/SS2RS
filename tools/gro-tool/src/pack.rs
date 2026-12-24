//! `gro-tool pack`: a mod folder to a `.gro` archive (a plain zip), after checking that nothing in
//! it may not be published (roadmap T13-010b).

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use ss2_vfs::{
    DirectoryVfs, Lint, MemoryVfs, ModCheckEnv, ModFinding, ModLayer, ModSpec, ModUnderTest,
    Severity, Vfs, VfsPath, check_install_mods, check_mods, mount_install,
};
use zip::CompressionMethod;
use zip::write::{SimpleFileOptions, ZipWriter};

/// File types no mod archive may hold: native code, help files and other archives (the same list
/// `cargo xtask guard` refuses everywhere).
const FORBIDDEN: &[&str] = &["gro", "dll", "exe", "chm"];

/// What a successful packing did.
pub struct Packed {
    /// The paths in the archive, in the order written.
    pub files: Vec<String>,
    /// Things the modder should read: files left out, warnings of the mod check.
    pub notes: Vec<String>,
}

/// Pack the files below `folder/Content/` into `output`. With `install` (the game's folder) the
/// references to game files are checked too and a byte-for-byte copy of a game file is refused.
///
/// # Errors
/// Every reason the folder is refused, one per line; or an I/O failure. Nothing is written then.
pub fn pack(folder: &Path, output: &Path, install: Option<&Path>) -> anyhow::Result<Packed> {
    let mut all = Vec::new();
    walk(folder, "", &mut all)?;
    all.sort_by_key(|(name, _)| name.to_lowercase());

    let (mut files, mut notes, mut refused) = (Vec::new(), Vec::new(), Vec::new());
    for (name, path) in all {
        let lower = name.to_lowercase();
        let extension = lower.rsplit_once('.').map_or("", |(_, e)| e);
        if FORBIDDEN.contains(&extension) {
            refused.push(format!(
                "{name}: a .{extension} file may not be in a mod (native code or a foreign archive)"
            ));
        } else if lower.split('/').any(|part| part == "serious sam 2") {
            refused.push(format!(
                "{name}: inside a 'Serious Sam 2' install folder: the game's files may not be shared"
            ));
        } else if lower.starts_with("content/") {
            files.push((name, path));
        } else {
            notes.push(format!("left out, not below Content/: {name}"));
        }
    }
    if files.is_empty() {
        refused.push("there is no file below Content/: give the folder that holds Content/".into());
    }

    if let Some(install) = install {
        let base = mount_install(install)
            .with_context(|| format!("cannot read the install {}", install.display()))?;
        for (name, path) in &files {
            let Ok(at) = VfsPath::new(name) else { continue };
            let same_size = base
                .stat(&at)
                .is_ok_and(|s| std::fs::metadata(path).is_ok_and(|m| m.len() == s.size));
            if same_size && base.read(&at)? == std::fs::read(path)? {
                refused.push(format!(
                    "{name}: a copy of the game's own file: a mod holds your own work only"
                ));
            }
        }
    }

    for finding in check(folder, install)? {
        let line = format!(
            "{} {}{}: {}",
            finding.code(),
            finding.path.as_deref().unwrap_or(""),
            if finding.path.is_some() { "" } else { "mod" },
            finding.message
        );
        match finding.severity() {
            Severity::Error => refused.push(line),
            Severity::Warning => notes.push(format!("warning {line}")),
            _ => {}
        }
    }
    if install.is_none() {
        notes.push(
            "references to the game's files were not checked (give --data <install folder>)".into(),
        );
    }
    if !refused.is_empty() {
        bail!("not packed:\n  {}", refused.join("\n  "));
    }

    write_zip(&files, output).with_context(|| format!("cannot write {}", output.display()))?;
    Ok(Packed {
        files: files.into_iter().map(|(name, _)| name).collect(),
        notes,
    })
}

/// The findings of the mod check (`ss2-doctor --mod-dir`) for `folder`.
fn check(folder: &Path, install: Option<&Path>) -> anyhow::Result<Vec<ModFinding>> {
    if let Some(install) = install {
        let spec = ModSpec::Folder(folder.to_path_buf());
        return Ok(check_install_mods(install, &[spec]).findings);
    }
    let vfs = DirectoryVfs::new(folder)?;
    let id = vfs
        .list(&VfsPath::new("content")?)
        .unwrap_or_default()
        .into_iter()
        .find_map(|e| e.name.strip_suffix(".mod").map(str::to_owned))
        .unwrap_or_else(|| "mod".into());
    let base = MemoryVfs::new();
    let env = ModCheckEnv {
        base: &base,
        loose: None,
        patch_level: None,
    };
    let under_test = ModUnderTest::new(id).with_layer(ModLayer::new("folder", vfs));
    let mut findings = check_mods(&env, &[under_test]).findings;
    // Against an empty base every reference to a game file looks broken.
    findings.retain(|f| {
        !matches!(
            f.lint,
            Lint::MissingModel
                | Lint::MissingResource
                | Lint::MissingFileReference
                | Lint::PatchTooOld
        )
    });
    Ok(findings)
}

/// Every file below `dir` as `(path with forward slashes, path on disk)`. Links are not followed.
fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) -> anyhow::Result<()> {
    let entries =
        std::fs::read_dir(dir).with_context(|| format!("cannot read {}", dir.display()))?;
    for entry in entries {
        let entry = entry?;
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            walk(&entry.path(), &format!("{name}/"), out)?;
        } else if kind.is_file() {
            out.push((name, entry.path()));
        }
    }
    Ok(())
}

/// Deflated, in the given order, with the fixed timestamp of the zip format's default: the same
/// folder always gives the same archive.
fn write_zip(files: &[(String, PathBuf)], output: &Path) -> anyhow::Result<()> {
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    let mut zip = ZipWriter::new(BufWriter::new(File::create(output)?));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, path) in files {
        zip.start_file(name.as_str(), options)?;
        std::io::copy(&mut File::open(path)?, &mut zip)?;
    }
    zip.finish()?.flush()?;
    Ok(())
}
