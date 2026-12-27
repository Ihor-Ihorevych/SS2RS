//! New versions of the game from the project's releases on GitHub (T12-029): is there one, fetch it, put it in place.
//!
//! * **Is there one?** GitHub answers `releases/latest` with a redirect to the newest published release that is neither a draft nor
//!   a pre-release, so the nightly builds are never offered. The game sends nothing about the player or the machine: it asks for one
//!   page, as a browser would. The Network page's "Look for new versions" turns it off.
//! * **Fetch and check** ([`fetch`]): with the system's own `curl`, over https only. The archive has to have the SHA-256 the release
//!   lists for it, and the new program has to start and name the version asked for, before anything in the game's folder changes.
//! * **Put in place** ([`install`]): each file is moved aside and the new one moved in; when one cannot be, all go back.
//!
//! Nothing is downloaded or replaced without a "yes" of the player. Where the game cannot replace itself (Android, a folder it may not
//! write to, a system the releases have no archive for) the browser opens the download instead.

pub(crate) mod fetch;
pub(crate) mod install;
pub(crate) mod sha256;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The page that leads to the newest release.
const LATEST: &str = "https://github.com/Ihor-Ihorevych/SS2RS/releases/latest";
/// What the address behind [`LATEST`] begins with; the rest is the tag.
const TAG_PAGE: &str = "https://github.com/Ihor-Ihorevych/SS2RS/releases/tag/";
/// Where the files of a release are, before `<tag>/<file>`.
const FILES: &str = "https://github.com/Ihor-Ihorevych/SS2RS/releases/download/";

/// The version of a release, `major.minor.patch`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Version(u32, u32, u32);

impl Version {
    /// `1.2.3`; `None` for anything else, a test version (`1.2.3-rc.1`) included.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| part.parse::<u32>().ok()).flatten()
        });
        let version = Self(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }

    /// The version of this program.
    pub(crate) fn own() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Self(0, 0, 0))
    }

    /// The version the address behind [`LATEST`] names; `None` when nothing was released yet (it then leads to the list).
    fn of_redirect(address: &str) -> Option<Self> {
        Self::parse(address.trim().strip_prefix(TAG_PAGE)?.strip_prefix('v')?)
    }

    /// The address of a file of this release.
    fn file(self, name: &str) -> String {
        format!("{FILES}v{self}/{name}")
    }

    /// The page of this release, for a browser.
    pub(crate) fn page(self) -> String {
        format!("{TAG_PAGE}v{self}")
    }

    /// The APK of this release, for a phone's browser.
    pub(crate) fn apk(self) -> String {
        self.file(&format!("ss2rs-{self}-android.apk"))
    }

    /// The folder in the archive for this machine, which is also the archive's name without its ending; `None` for a system the
    /// releases have none for (`.github/workflows/release.yml`).
    fn folder(self) -> Option<String> {
        let target = if cfg!(all(windows, target_arch = "x86_64")) {
            "x86_64-pc-windows-msvc"
        } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            "x86_64-unknown-linux-gnu"
        } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            "aarch64-apple-darwin"
        } else {
            return None;
        };
        Some(format!("ss2rs-{self}-{target}"))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// The newest release, if it is newer than this program. Blocks on the network: for a thread of its own.
pub(crate) fn newer() -> Option<Version> {
    let newest = match fetch::redirect(LATEST) {
        Ok(address) => Version::of_redirect(&address)?,
        Err(why) => {
            tracing::info!("no look for a new version: {why}");
            return None;
        }
    };
    tracing::info!("this is {}, the newest release is {newest}", Version::own());
    (newest > Version::own()).then_some(newest)
}

/// Whether this program is one a release may replace: not a developer's own build in Cargo's `target` folder, and not a test.
pub(crate) fn replaceable(program: &Path) -> bool {
    let of_cargo = program.parent().is_some_and(|dir| {
        dir.ends_with("deps") || dir.join(".cargo-lock").exists() || dir.join("deps").is_dir()
    });
    !of_cargo && !cfg!(test)
}

/// Fetch the archive of `version` and put its files in the place of those beside `program`. `Err` says why not, for the log; the
/// game is then as it was. Blocks for as long as the download takes: for a thread of its own.
pub(crate) fn fetch_and_install(version: Version, program: &Path) -> Result<(), String> {
    let folder = version
        .folder()
        .ok_or("the releases have no archive for this system")?;
    bring(&version.file(""), &folder, version, program)
}

/// [`fetch_and_install`] from the release whose files are at `files`, out of the archive with the folder `folder` in it.
fn bring(files: &str, folder: &str, version: Version, program: &Path) -> Result<(), String> {
    let archive = format!("{folder}.{}", if cfg!(windows) { "zip" } else { "tar.gz" });
    let work = install::WorkFolder::new(program)?;
    let sums = fetch::text(&format!("{files}SHA256SUMS"))?;
    let wanted = sha256::listed(&sums, &archive)
        .ok_or_else(|| format!("SHA256SUMS does not list {archive}"))?;
    let file = work.path().join(&archive);
    fetch::file(&format!("{files}{archive}"), &file)?;
    let got = sha256::of_file(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    if got != wanted {
        return Err(format!("{archive} arrived damaged ({got}, not {wanted})"));
    }
    fetch::unpack(&file)?;
    let new = work.path().join(folder);
    install::starts_as(&new.join(install::app_name()), version)?;
    install::swap(&new, program)
}

/// How many bytes of the archive are here so far, for the line that shows the download goes on.
pub(crate) fn fetched_bytes(program: &Path) -> u64 {
    let Ok(files) = std::fs::read_dir(install::work_path(program)) else {
        return 0;
    };
    files
        .flatten()
        .filter(|f| f.file_name().to_string_lossy().starts_with("ss2rs-"))
        .filter_map(|f| f.metadata().ok())
        .filter(std::fs::Metadata::is_file)
        .map(|m| m.len())
        .sum()
}

/// The program to start when this one has ended: the updated game.
static START_AFTER: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Start `program` once this one has saved everything and closed its window ([`start_the_new_one`]).
pub(crate) fn restart_with(program: PathBuf) {
    if let Ok(mut after) = START_AFTER.lock() {
        *after = Some(program);
    }
}

/// At the very end of the program: start the updated game with the arguments of this one, if the player asked for it.
pub(crate) fn start_the_new_one() {
    let Some(program) = START_AFTER.lock().ok().and_then(|mut after| after.take()) else {
        return;
    };
    match std::process::Command::new(&program)
        .args(std::env::args_os().skip(1))
        .spawn()
    {
        Ok(_) => tracing::info!("started {}", program.display()),
        Err(e) => tracing::error!("{} did not start: {e}", program.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_read_and_compared_as_numbers() {
        let v = |text| Version::parse(text);
        assert_eq!(v("0.1.0"), Some(Version(0, 1, 0)));
        assert!(v("0.10.0") > v("0.9.9"));
        assert!(v("1.0.0") > v("0.99.99"));
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "1.2.3-rc.1",
            "v1.2.3",
            "1..3",
            "+1.2.3",
            "1.2.99999999999",
        ] {
            assert_eq!(v(bad), None, "{bad}");
        }
        assert!(Version::own() > Version(0, 0, 0));
    }

    #[test]
    fn the_newest_release_is_read_from_where_github_leads() {
        let at = Version::of_redirect;
        assert_eq!(
            at("https://github.com/Ihor-Ihorevych/SS2RS/releases/tag/v0.2.0\n"),
            Some(Version(0, 2, 0))
        );
        // Nothing released yet; the nightly; another project; a page in between.
        for other in [
            "https://github.com/Ihor-Ihorevych/SS2RS/releases",
            "https://github.com/Ihor-Ihorevych/SS2RS/releases/tag/nightly",
            "https://github.com/somebody/else/releases/tag/v9.0.0",
            "https://github.com/login",
            "",
        ] {
            assert_eq!(at(other), None, "{other}");
        }
    }

    /// The names are those `release.yml` gives the files, and a browser gets every address.
    #[test]
    fn the_files_have_the_names_the_release_gives_them() {
        let workflow = include_str!("../../../.github/workflows/release.yml");
        assert!(workflow.contains("name=ss2rs-${version}-${target}"));
        assert!(workflow.contains("name=ss2rs-${version}-android"));
        assert!(workflow.contains("sha256sum ss2rs-* > SHA256SUMS"));
        let v = Version(0, 2, 0);
        assert_eq!(
            v.apk(),
            "https://github.com/Ihor-Ihorevych/SS2RS/releases/download/v0.2.0/ss2rs-0.2.0-android.apk"
        );
        for address in [v.apk(), v.page()] {
            assert!(ss2_platform::link::is_plain_https(&address), "{address}");
        }
    }

    /// What the game of a player with an older version does after a "yes" (T12-031): the newest published release is found by GitHub's
    /// "latest" mark, fetched, compared with its `SHA256SUMS`, put in the place of the program and started there. After every release
    /// on each system by `.github/workflows/after-release.yml`; by hand: `cargo test -p ss2-app --lib -- --ignored the_newest_release`.
    #[test]
    #[ignore = "downloads the newest release"]
    fn the_newest_release_arrives_and_takes_the_place_of_a_program() {
        let address = fetch::redirect(LATEST).expect("GitHub answers");
        let version = Version::of_redirect(&address).expect("a published release");
        // Not every folder's name is in the letters of the system's language (T12-035).
        let game = tempfile::Builder::new()
            .prefix("Гра Сем ")
            .tempdir()
            .expect("a folder");
        let program = game.path().join(install::app_name());
        for (file, old) in [
            (program.clone(), "old"),
            (game.path().join("NOTICE"), "old"),
        ] {
            std::fs::write(file, old).expect("written");
        }
        fetch_and_install(version, &program).expect("installed");
        install::starts_as(&program, version).expect("starts from the player's folder");
        let size = std::fs::metadata(&program).map_or(0, |m| m.len());
        println!("{version} is in place: {size} bytes");
        assert!(size > 10_000_000);
        assert!(std::fs::read(game.path().join("NOTICE")).is_ok_and(|text| text.len() > 100));
        // What the next start of the game removes.
        install::tidy(&program);
        let left: Vec<_> = std::fs::read_dir(game.path())
            .expect("the folder")
            .flatten()
            .map(|f| f.file_name())
            .collect();
        assert_eq!(left.len(), 2, "{left:?}");
    }

    /// The whole way with the real programs and the real GitHub, from the nightly build (it has the version of this one's sources, or a
    /// newer one). By hand: `cargo test -p ss2-app --lib -- --ignored the_nightly_build_arrives --nocapture`.
    #[test]
    #[ignore = "downloads the nightly build"]
    fn the_nightly_build_arrives_and_takes_the_place_of_a_program() {
        let files = format!("{FILES}nightly/");
        let sums = fetch::text(&format!("{files}SHA256SUMS")).expect("the list");
        let target = Version(0, 0, 0).folder().expect("a system with releases");
        let target = target.strip_prefix("ss2rs-0.0.0-").expect("a target");
        let name = sums
            .split_whitespace()
            .find(|word| word.contains(target))
            .expect("an archive for this system");
        let folder = name.trim_end_matches(".zip").trim_end_matches(".tar.gz");
        let version = folder.trim_start_matches("ss2rs-").split('-').next();
        let version = version.and_then(Version::parse).expect("a version");
        let game = tempfile::tempdir().expect("a folder");
        let program = game.path().join("the game.exe");
        std::fs::write(&program, "old").expect("written");
        std::fs::write(game.path().join("NOTICE"), "old").expect("written");
        bring(&files, folder, version, &program).expect("brought");
        let size = |name: &str| std::fs::metadata(game.path().join(name)).map_or(0, |m| m.len());
        println!("{folder}: {} bytes", size("the game.exe"));
        assert!(size("the game.exe") > 10_000_000);
        assert!(size("NOTICE") > 100);
        assert!(!game.path().join("LICENSE").exists(), "it was not there");
        assert!(!install::work_path(&program).exists());
        install::starts_as(&program, version).expect("starts");
        // Another version than the one asked for is refused, and what is there stays.
        let refused = bring(&files, folder, Version(98, 0, 0), &program);
        assert!(refused.is_err_and(|why| why.contains("the new version says")));
        install::starts_as(&program, version).expect("still starts");
    }
}
