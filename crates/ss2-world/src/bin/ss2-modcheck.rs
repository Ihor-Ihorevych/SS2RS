//! The mod check with the references inside the game files (T13-009b): what `ss2-doctor --mod` checks, and the files
//! that levels, models, materials and parameter files name. It lives here because `ss2-vfs` cannot read those formats.

use std::path::PathBuf;
use std::process::ExitCode;

use ss2_vfs::{ModSpec, check_install_mods_with, installed_mod_names};
use ss2_world::mod_refs::MetaReferences;

const USAGE: &str =
    "Usage: ss2-modcheck [FOLDER] (--mod NAME | --mod-dir DIR | --all-mods)... [--json]

Checks mods of the install in FOLDER (else SS2_DATA_DIR), as ss2-doctor --mod does, and also the files
that the mod's levels, models, materials and parameter files name.

Exit code: 0 no error (warnings allowed), 1 errors found, 2 wrong command line.
";

fn main() -> ExitCode {
    let mut folder: Option<String> = None;
    let mut specs: Vec<ModSpec> = Vec::new();
    let (mut all, mut json) = (false, false);
    let mut args = std::env::args().skip(1);
    let wrong = |why: &str| {
        eprintln!("ss2-modcheck: {why}\n\n{USAGE}");
        ExitCode::from(2)
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                print!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "--all-mods" => all = true,
            "--json" => json = true,
            "--mod" | "--mod-dir" => {
                let Some(value) = args.next().filter(|v| !v.is_empty()) else {
                    return wrong(&format!("{arg} needs a value"));
                };
                specs.push(if arg == "--mod" {
                    ModSpec::Installed(value)
                } else {
                    ModSpec::Folder(PathBuf::from(value))
                });
            }
            other if other.starts_with('-') => return wrong(&format!("unknown option {other}")),
            _ if folder.is_some() => return wrong("only one folder can be checked"),
            _ => folder = Some(arg),
        }
    }
    let Some(folder) =
        folder.or_else(|| std::env::var("SS2_DATA_DIR").ok().filter(|v| !v.is_empty()))
    else {
        return wrong("give the install folder, or set SS2_DATA_DIR");
    };
    if all {
        let known: Vec<String> = specs
            .iter()
            .filter_map(|s| match s {
                ModSpec::Installed(name) => Some(name.to_lowercase()),
                ModSpec::Folder(_) => None,
            })
            .collect();
        specs.extend(
            installed_mod_names(&folder)
                .into_iter()
                .filter(|n| !known.contains(&n.to_lowercase()))
                .map(ModSpec::Installed),
        );
    }
    if specs.is_empty() && !all {
        return wrong("name a mod to check");
    }
    let report = check_install_mods_with(&folder, &specs, Some(&MetaReferences));
    if json {
        print!("{}", report.to_json());
    } else {
        print!("{}", report.render());
    }
    ExitCode::from(u8::from(report.exit_code() != 0))
}
