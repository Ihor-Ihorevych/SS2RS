//! The references inside the game's binary files, for the mod check (T13-009b, RFC 0015).

use ss2_meta::Container;
use ss2_vfs::{ReferenceReader, VfsPath};

/// Reads the file table of a `CTSEMETA` container (`.ctl`, `.ep`, `.mat`, `.mdl`, `.rsc`, `.wld`), where such a file
/// names the files it refers to. The typed format readers are not asked.
pub struct MetaReferences;

impl ReferenceReader for MetaReferences {
    fn references(&self, _path: &VfsPath, bytes: &[u8]) -> Result<Vec<String>, String> {
        let container = Container::parse(bytes).map_err(|e| e.to_string())?;
        Ok(container.files.iter().map(|f| f.path.to_string()).collect())
    }
}

#[cfg(test)]
mod tests {
    use ss2_testkit::fixtures::ctsemeta::MetaBuilder;
    use ss2_vfs::{MemoryVfs, ModCheckEnv, ModLayer, ModReport, ModUnderTest, check_mods_with};

    use super::*;

    /// A container that names `files`.
    fn naming(files: &[&str]) -> Vec<u8> {
        let mut meta = MetaBuilder::new();
        for file in files {
            meta.file_ref(file, 0);
        }
        meta.build().unwrap()
    }

    fn memory(files: &[(&str, Vec<u8>)]) -> MemoryVfs {
        let mut vfs = MemoryVfs::new();
        for (path, bytes) in files {
            vfs.insert(path, bytes.clone()).unwrap();
        }
        vfs
    }

    fn a_mod(id: &str, nfo: &str, files: &[(&str, Vec<u8>)]) -> ModUnderTest {
        let mut files = files.to_vec();
        let (mod_file, nfo_file) = (format!("Content/{id}.mod"), format!("Content/{id}.nfo"));
        files.push((&mod_file, b"MODULES = Sam2Game ;".to_vec()));
        files.push((&nfo_file, nfo.as_bytes().to_vec()));
        ModUnderTest::new(id).with_layer(ModLayer::new("a.gro", memory(&files)))
    }

    fn check(base: &MemoryVfs, mods: &[ModUnderTest], context: &[ModUnderTest]) -> ModReport {
        let env = ModCheckEnv {
            base,
            loose: None,
            patch_level: None,
        };
        check_mods_with(&env, mods, context, Some(&MetaReferences))
    }

    fn messages(report: &ModReport, code: &str) -> Vec<String> {
        report
            .findings
            .iter()
            .filter(|f| f.code() == code)
            .map(|f| f.message.clone())
            .collect()
    }

    const NFO: &str = "NAME = \"A\" ;\nAUTHOR = \"B\" ;";

    #[test]
    fn a_name_inside_a_model_that_leads_nowhere_is_reported_and_a_bad_file_too() {
        let base = memory(&[("Content/Base/skin.tex", b"x".to_vec())]);
        let m = a_mod(
            "m",
            NFO,
            &[
                (
                    "Content/M/a.mdl",
                    naming(&[
                        "Content/base/Skin.tex",
                        "Content/M/own.tex",
                        "Content/M/gone.tex",
                    ]),
                ),
                ("Content/M/own.tex", b"x".to_vec()),
                ("Content/M/broken.ep", b"not a container".to_vec()),
            ],
        );
        let report = check(&base, &[m], &[]);
        let dangling = messages(&report, "MOD037");
        assert_eq!(dangling.len(), 1, "{dangling:?}");
        assert!(
            dangling[0].ends_with("(1): Content/M/gone.tex"),
            "{dangling:?}"
        );
        assert_eq!(messages(&report, "MOD047").len(), 1);
        assert_eq!(report.errors(), 0, "both are warnings");
        let json = report.to_json();
        assert!(json.contains("\"code\": \"MOD037\""), "{json}");
        assert!(json.contains("\"warnings\": 2"), "{json}");
    }

    #[test]
    fn what_the_replaced_base_file_names_in_vain_is_not_the_mods_fault() {
        let base = memory(&[("Content/w.wld", naming(&["Content/never.tex"]))]);
        let m = a_mod(
            "m",
            NFO,
            &[(
                "Content/w.wld",
                naming(&["Content/never.tex", "Content/new.tex"]),
            )],
        );
        let dangling = messages(&check(&base, &[m], &[]), "MOD037");
        assert_eq!(dangling.len(), 1);
        assert!(
            dangling[0].ends_with("(1): Content/new.tex"),
            "{dangling:?}"
        );
    }

    #[test]
    fn a_required_mod_and_a_replace_history_resolve_names() {
        let base = memory(&[]);
        let needs = "NAME = \"A\" ;\nAUTHOR = \"B\" ;\nREQUIRES_MOD = \"lib\" ;";
        let files = [
            (
                "Content/M/a.rsc",
                naming(&["Content/Lib/x.tex", "Content/old.tex"]),
            ),
            (
                "Content/m/ReplaceHistory.txt",
                b"\"Content/old.tex\" \"Content/M/new.tex\"".to_vec(),
            ),
            ("Content/M/new.tex", b"x".to_vec()),
        ];
        let lib = a_mod("lib", NFO, &[("Content/Lib/x.tex", b"x".to_vec())]);
        let report = check(&base, &[a_mod("m", needs, &files)], &[lib]);
        assert!(
            messages(&report, "MOD037").is_empty(),
            "{}",
            report.render()
        );
        let report = check(&base, &[a_mod("m", needs, &files)], &[]);
        assert_eq!(messages(&report, "MOD037").len(), 1, "without the mod");
    }

    #[test]
    fn files_beside_the_archives_are_named_as_not_loaded() {
        let base = memory(&[]);
        let m = a_mod("m", NFO, &[])
            .with_loose_file("Content/m/notes.txt")
            .with_loose_file("Content/m/ReplaceHistory.txt")
            .with_loose_file("Content/m/tool.exe");
        let report = check(&base, &[m], &[]);
        let loose = messages(&report, "MOD048");
        assert_eq!(loose.len(), 1);
        assert!(loose[0].ends_with("(1): Content/m/notes.txt"), "{loose:?}");
        assert!(messages(&report, "MOD046")[0].contains("tool.exe"));
    }

    #[test]
    fn an_installed_required_mod_is_read_for_its_files_only() {
        use ss2_testkit::fixtures::ZipBuilder;
        let dir = tempfile::tempdir().unwrap();
        let gro = |path: std::path::PathBuf, name: &str, bytes: Vec<u8>| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let zip = ZipBuilder::new().add(name, bytes).finish().unwrap();
            std::fs::write(path, zip).unwrap();
        };
        let content = dir.path().join("Content");
        gro(
            dir.path().join("All_PC_01.gro"),
            "Content/x.txt",
            b"x".to_vec(),
        );
        gro(
            content.join("lib").join("lib.gro"),
            "Content/Lib/x.tex",
            b"x".to_vec(),
        );
        gro(
            content.join("m").join("m.gro"),
            "Content/M/a.mat",
            naming(&["Content/Lib/x.tex"]),
        );
        std::fs::write(content.join("m.nfo"), "REQUIRES_MOD = \"lib\" ;").unwrap();
        let spec = [ss2_vfs::ModSpec::Installed("m".to_owned())];
        let report = ss2_vfs::check_install_mods_with(dir.path(), &spec, Some(&MetaReferences));
        assert_eq!(report.mods.len(), 1);
        assert!(
            messages(&report, "MOD037").is_empty(),
            "{}",
            report.render()
        );
    }
}
