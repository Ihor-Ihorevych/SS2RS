//! `asset-export coverage`: open every file of an install with the loader of its type and count
//! what loads (roadmap T02-031).
//!
//! "Loaded" means that the reader of the type accepted the whole file. Two exceptions: `.ogg` is
//! only probed (headers and length, no samples decoded), `.ogv` has its headers and pages read
//! (no frame decoded). The `.preload` and `.srt` readers never refuse a file. A file of a type
//! with no reader is still read (so a damaged archive entry shows) and is counted apart.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use serde_json::{Value, json};
use ss2_meta::Container;
use ss2_vfs::{
    ArchiveVfs, DirectoryVfs, EntryKind, Vfs, VfsPath, archive_load_order, mount_install,
};

use crate::error::{ExportError, Result};

type Check = fn(&[u8]) -> std::result::Result<(), String>;

macro_rules! reads {
    ($read:expr) => {
        |b: &[u8]| $read(b).map(drop).map_err(|e| e.to_string())
    };
}

fn utf8(b: &[u8]) -> std::result::Result<&str, String> {
    std::str::from_utf8(b).map_err(|e| e.to_string())
}

/// The reader of files with extension `ext` (lower case, no dot): its name and the check.
fn loader(ext: &str) -> Option<(&'static str, Check)> {
    let found: (&'static str, Check) = match ext {
        "ans" => (
            "ss2-format-ans",
            reads!(ss2_format_ans::AnimSet::from_bytes),
        ),
        "bmf" => ("ss2-format-bmf", reads!(ss2_format_bmf::Mesh::from_bytes)),
        "cb" => (
            "ss2-format-cb",
            reads!(ss2_format_cb::CharacterBehavior::from_bytes),
        ),
        "ctl" => (
            "ss2-format-rsc",
            reads!(ss2_format_rsc::CharacterTool::from_bytes),
        ),
        "dem" => ("ss2-format-dem", reads!(ss2_format_dem::Demo::from_bytes)),
        "ep" => (
            "ss2-format-ep",
            reads!(ss2_format_ep::EntityParams::from_bytes),
        ),
        "fnt" => ("ss2-format-fnt", reads!(ss2_format_fnt::Font::from_bytes)),
        "lfx" => (
            "ss2-format-fx",
            reads!(ss2_format_fx::lfx::FlareConfiguration::from_bytes),
        ),
        "mat" => (
            "ss2-format-mat",
            reads!(ss2_format_mat::PhysicalMaterial::from_bytes),
        ),
        "mas" => (
            "ss2-format-mat",
            reads!(ss2_format_mat::MovingAnimationScheme::from_bytes),
        ),
        "mdl" => ("ss2-format-mdl", reads!(ss2_format_mdl::Model::from_bytes)),
        "mtr" => (
            "ss2-format-mtr",
            reads!(ss2_format_mtr::MaterialFile::from_bytes),
        ),
        "pfx" => (
            "ss2-format-fx",
            reads!(ss2_format_fx::pfx::Effect::from_bytes),
        ),
        "rsc" => (
            "ss2-format-rsc",
            reads!(ss2_format_rsc::ResourceDatabase::from_bytes),
        ),
        "sca" => (
            "ss2-format-mat",
            reads!(ss2_format_mat::AnimationScheme::from_bytes),
        ),
        "scp" => (
            "ss2-format-mat",
            reads!(ss2_format_mat::ParticleScheme::from_bytes),
        ),
        "scs" => (
            "ss2-format-mat",
            reads!(ss2_format_mat::SoundScheme::from_bytes),
        ),
        "skl" => ("ss2-format-skl", reads!(ss2_format_skl::Skeleton::parse)),
        "tex" => (
            "ss2-format-tex",
            reads!(ss2_format_tex::Texture::from_bytes),
        ),
        "tfx" => (
            "ss2-format-fx",
            reads!(ss2_format_fx::tfx::TextEffectConfiguration::from_bytes),
        ),
        "vfx" => (
            "ss2-format-fx",
            reads!(ss2_format_fx::vfx::VibrationEffect::from_bytes),
        ),
        "wld" => ("ss2-format-wld", reads!(ss2_format_wld::World::from_bytes)),
        "wav" => ("ss2-audio (decode)", reads!(ss2_audio::decode::decode)),
        "ogg" => ("ss2-audio (probe)", reads!(ss2_audio::decode::probe)),
        "ogv" => ("ss2-video (headers)", |b| {
            ss2_video::Movie::open(b.to_vec())
                .map(drop)
                .map_err(|e| format!("{e:?}"))
        }),
        "nfo" => ("ss2-vfs", reads!(ss2_vfs::Nfo::parse)),
        "mod" => ("ss2-vfs", |b| {
            ss2_vfs::ModManifest::parse(utf8(b)?)
                .map(drop)
                .map_err(|e| e.to_string())
        }),
        "preload" => ("ss2-vfs (never fails)", |b| {
            ss2_vfs::parse_preload(b);
            Ok(())
        }),
        "srt" => ("ss2-video (never fails)", |b| {
            let _ = ss2_video::parse_cues(b);
            Ok(())
        }),
        _ => return None,
    };
    Some(found)
}

/// The counts of one file type.
#[derive(Default)]
struct Row {
    files: usize,
    loaded: usize,
    failed: usize,
    errors: Vec<String>,
}

/// The table being built.
pub struct Coverage {
    max_errors: usize,
    rows: BTreeMap<String, Row>,
    /// (extension, container format version, `$Version` string) of every CTSEMETA file.
    versions: BTreeMap<(String, u32, String), usize>,
}

impl Coverage {
    /// An empty table that keeps the first `max_errors` errors of each type.
    pub fn new(max_errors: usize) -> Self {
        Self {
            max_errors,
            rows: BTreeMap::new(),
            versions: BTreeMap::new(),
        }
    }

    /// Count one file: `name` is what errors call it, `ext` its extension and `bytes` what
    /// reading it gave.
    fn add(&mut self, name: &str, ext: &str, bytes: std::result::Result<Vec<u8>, String>) {
        let row = self.rows.entry(ext.to_string()).or_default();
        row.files += 1;
        let outcome = bytes.and_then(|b| {
            if b.starts_with(b"CTSEMETA")
                && let Some((format, version)) = header(&b)
            {
                *self
                    .versions
                    .entry((ext.to_string(), format, version))
                    .or_default() += 1;
            }
            let Some((_, check)) = loader(ext) else {
                return Ok(false);
            };
            // One file that trips a reader must not end the run.
            catch_unwind(AssertUnwindSafe(|| check(&b)))
                .unwrap_or_else(|_| Err("the reader panicked".to_string()))
                .map(|()| true)
        });
        match outcome {
            Ok(loaded) => row.loaded += usize::from(loaded),
            Err(e) => {
                row.failed += 1;
                if row.errors.len() < self.max_errors {
                    row.errors.push(format!("{name}: {e}"));
                }
            }
        }
    }

    /// Count every file of `vfs`. `prefix` goes before each path in an error, and `skip` says
    /// which paths are left out.
    ///
    /// # Errors
    /// [`ExportError::Read`] if a folder cannot be listed.
    pub fn walk(&mut self, vfs: &dyn Vfs, prefix: &str, skip: &dyn Fn(&str) -> bool) -> Result<()> {
        let mut stack = vec![VfsPath::root()];
        let mut files = BTreeSet::new();
        while let Some(dir) = stack.pop() {
            let listed = vfs
                .list(&dir)
                .map_err(|e| ExportError::read(dir.as_str(), e))?;
            for child in listed {
                let path = dir
                    .join(&child.name)
                    .map_err(|e| ExportError::read(&child.name, e))?;
                if skip(path.as_str()) {
                    continue;
                }
                if child.kind == EntryKind::Dir {
                    stack.push(path);
                } else {
                    files.insert(path.as_str().to_string());
                }
            }
        }
        for file in files {
            let path = VfsPath::new(&file).map_err(|e| ExportError::read(&file, e))?;
            // A folder map that only borrows the extension of the `KEY = "value"` files.
            let ext = if path.file_name() == Some("vibrofxdescriptor.nfo") {
                "vibro.nfo".to_string()
            } else {
                path.extension().unwrap_or("").to_ascii_lowercase()
            };
            let bytes = vfs.read(&path).map_err(|e| e.to_string());
            self.add(&format!("{prefix}{file}"), &ext, bytes);
        }
        Ok(())
    }

    /// Number of files that a reader refused or that could not be read.
    pub fn failed(&self) -> usize {
        self.rows.values().map(|r| r.failed).sum()
    }

    /// The table as `{"types": [..], "versions": [..], "totals": {..}}`.
    pub fn to_json(&self) -> Value {
        let types: Vec<Value> = self
            .rows
            .iter()
            .map(|(ext, r)| {
                json!({
                    "type": ext,
                    "loader": loader(ext).map(|(name, _)| name),
                    "files": r.files,
                    "loaded": r.loaded,
                    "failed": r.failed,
                    "errors": r.errors,
                })
            })
            .collect();
        let versions: Vec<Value> = self
            .versions
            .iter()
            .map(|((ext, format, version), files)| {
                json!({ "type": ext, "format": format, "version": version, "files": files })
            })
            .collect();
        let with_loader = || self.rows.iter().filter(|(e, _)| loader(e).is_some());
        json!({
            "types": types,
            "versions": versions,
            "totals": {
                "files": self.rows.values().map(|r| r.files).sum::<usize>(),
                "with_loader": with_loader().map(|(_, r)| r.files).sum::<usize>(),
                "loaded": self.rows.values().map(|r| r.loaded).sum::<usize>(),
                "failed": self.failed(),
            },
        })
    }

    /// The table as text; with `versions`, also the container versions per type.
    pub fn to_text(&self, versions: bool) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "{:<9} {:>6} {:>6} {:>6}  loader",
            "type", "files", "loaded", "failed"
        );
        for (ext, r) in &self.rows {
            let (name, loaded) = match loader(ext) {
                Some((name, _)) => (name, r.loaded.to_string()),
                None => ("no loader", "-".to_string()),
            };
            let ext = if ext.is_empty() { "(none)" } else { ext };
            let _ = writeln!(
                out,
                "{ext:<9} {:>6} {loaded:>6} {:>6}  {name}",
                r.files, r.failed
            );
        }
        let t = &self.to_json()["totals"];
        let _ = writeln!(
            out,
            "total: {} files, {} of a type with a loader, {} loaded, {} failed",
            t["files"], t["with_loader"], t["loaded"], t["failed"]
        );
        for r in self.rows.values() {
            for e in &r.errors {
                let _ = writeln!(out, "error: {e}");
            }
        }
        if versions {
            let _ = writeln!(out, "\nCTSEMETA versions (type, format, files, $Version):");
            for ((ext, format, version), files) in &self.versions {
                let _ = writeln!(out, "{ext:<9} {format} {files:>6}  {version}");
            }
        }
        out
    }
}

/// Format version and `$Version` string of a CTSEMETA file, if the header can be read.
fn header(bytes: &[u8]) -> Option<(u32, String)> {
    let c = Container::parse(bytes).ok()?;
    Some((
        c.header.format_version,
        c.header.version_string.into_owned(),
    ))
}

/// Check the whole install in `dir`: the archives as the game sees them (the newest patch wins),
/// or with `each_archive` every copy in every archive; then the loose files beside them.
///
/// # Errors
/// [`ExportError::Read`] if the folder or an archive cannot be opened.
pub fn check_install(dir: &Path, each_archive: bool, max_errors: usize) -> Result<Coverage> {
    let fail = |what: &Path, e: &dyn std::fmt::Display| ExportError::read(what.display(), e);
    let mut table = Coverage::new(max_errors);
    if each_archive {
        let mut names = Vec::new();
        for entry in std::fs::read_dir(dir).map_err(|e| fail(dir, &e))? {
            let name = entry.map_err(|e| fail(dir, &e))?.file_name();
            let name = name.to_string_lossy().into_owned();
            if name.to_ascii_lowercase().ends_with(".gro") {
                names.push(name);
            }
        }
        for name in archive_load_order(names) {
            let path = dir.join(&name);
            let archive = ArchiveVfs::from_file(&path).map_err(|e| fail(&path, &e))?;
            table.walk(&archive, &format!("{name}:"), &|_| false)?;
        }
    } else {
        let vfs = mount_install(dir).map_err(|e| fail(dir, &e))?;
        table.walk(&vfs, "", &|_| false)?;
    }
    let loose = DirectoryVfs::new(dir).map_err(|e| fail(dir, &e))?;
    // The archives are covered above; `Bin` holds the original's programs.
    table.walk(&loose, "loose:", &|p| {
        p.eq_ignore_ascii_case("bin") || p.to_ascii_lowercase().ends_with(".gro")
    })?;
    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_vfs::MemoryVfs;

    fn run(files: &[(&str, &[u8])], max_errors: usize) -> Coverage {
        let vfs = MemoryVfs::from_files(files.iter().copied()).unwrap();
        let mut table = Coverage::new(max_errors);
        table.walk(&vfs, "", &|_| false).unwrap();
        table
    }

    #[test]
    fn good_bad_and_unknown_files_are_counted_apart() {
        let table = run(
            &[
                ("a/good.mod", b"MODULES = Game ;"),
                ("a/bad1.tex", b"nonsense"),
                ("a/bad2.tex", b"nonsense"),
                ("b/thing.zzz", b"?"),
            ],
            1,
        );
        assert_eq!(table.failed(), 2);
        let j = table.to_json();
        assert_eq!(
            j["totals"],
            json!({ "files": 4, "with_loader": 3, "loaded": 1, "failed": 2 })
        );
        let tex = &j["types"][1];
        assert_eq!((&tex["type"], &tex["failed"]), (&json!("tex"), &json!(2)));
        assert_eq!(tex["errors"].as_array().unwrap().len(), 1, "the error cap");
        assert!(
            tex["errors"][0]
                .as_str()
                .unwrap()
                .starts_with("a/bad1.tex: ")
        );
        assert_eq!(j["types"][2]["loader"], Value::Null);
        let text = table.to_text(false);
        assert!(text.contains("no loader"), "{text}");
        assert!(text.contains("error: a/bad1.tex"), "{text}");
    }

    #[test]
    fn container_versions_are_listed_per_type() {
        let meta = ss2_testkit::fixtures::ctsemeta::MetaBuilder::new()
            .build()
            .unwrap();
        let table = run(&[("x.zzz", &meta), ("y.zzz", &meta)], 3);
        let j = table.to_json();
        assert_eq!(j["versions"][0]["format"], 8);
        assert_eq!(j["versions"][0]["files"], 2);
        assert!(table.to_text(true).contains("$Version"));
    }

    /// The types whose files are CTSEMETA.
    const META: [&str; 21] = [
        "ans", "bmf", "cb", "ctl", "ep", "fnt", "lfx", "mas", "mat", "mdl", "mtr", "pfx", "rsc",
        "sca", "scp", "scs", "skl", "tex", "tfx", "vfx", "wld",
    ];

    /// What the reader of `ext` says to `bytes`.
    fn refusal(ext: &str, bytes: &[u8]) -> String {
        let (_, check) = loader(ext).unwrap();
        check(bytes).expect_err(ext)
    }

    /// A file of a build the install does not have, with a layout the reader does not know.
    fn unknown_build(format: u32) -> Vec<u8> {
        let mut b = ss2_testkit::fixtures::ctsemeta::MetaBuilder::new();
        b.version("$Version: Serious Sam 2; 9.999.00:1; 2099-mod$")
            .format_version(format);
        b.build().unwrap()
    }

    #[test]
    fn every_reader_says_which_build_wrote_a_file_it_refuses() {
        let changed = unknown_build(8);
        for ext in META {
            let e = refusal(ext, &changed);
            assert!(e.contains("9.999.00"), "{ext}: {e}");
            assert!(e.contains("format 8"), "{ext}: {e}");
        }
    }

    #[test]
    fn every_reader_refuses_a_newer_container_format_by_number() {
        let newer = unknown_build(9);
        for ext in META {
            let e = refusal(ext, &newer);
            assert!(e.contains("format version 9"), "{ext}: {e}");
            assert!(e.contains("9.999.00"), "{ext}: {e}");
            assert_eq!(e.matches("9.999.00").count(), 1, "{ext}: {e}");
        }
    }

    #[test]
    fn skipped_paths_are_not_counted() {
        let vfs = MemoryVfs::from_files([("Bin/a.dll", b"x".as_slice()), ("b.dll", b"x")]).unwrap();
        let mut table = Coverage::new(1);
        table
            .walk(&vfs, "loose:", &|p| p.eq_ignore_ascii_case("bin"))
            .unwrap();
        assert_eq!(table.to_json()["totals"]["files"], 1);
    }
}
