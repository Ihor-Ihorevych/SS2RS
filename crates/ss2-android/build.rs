//! Compiles the Java half of the game-data import (`java/`) into a DEX that `src/import.rs` embeds and loads at run time
//! (T03-007, `docs/ANDROID.md`). The app has no Java code of its own (a plain `NativeActivity`), and `NativeActivity` cannot
//! receive the result of the system's folder picker, so the picker and the document-tree access live in one small class that
//! is loaded with `dalvik.system.InMemoryDexClassLoader` (Android 8, our minimum).
//!
//! Needs a JDK (`javac`, 11 or newer) and the Android SDK (`ANDROID_HOME`) with a platform (`android.jar`) and build-tools
//! (`d8`), which `scripts/android-apk.sh` needs as well. Only runs for an Android target. When the tools are missing the build
//! stops with the reason; `SS2_NO_JAVA=1` builds without the picker instead (a compile check on a machine with no SDK): the
//! picker then reports that this build has none.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    // Newer phones may give memory in pages of 16 KB, and Android 15 and newer load no library there that is laid out for
    // 4 KB. NDK 28 does this by itself, an older one (CI has 27) has to be told (T03-124).
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-arg-cdylib=-Wl,-z,max-page-size=16384");
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=java");
    for var in [
        "ANDROID_HOME",
        "ANDROID_SDK_ROOT",
        "JAVA_HOME",
        "SS2_NO_JAVA",
    ] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let dex = out.join("ss2_import.dex");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("android")
        || env::var_os("SS2_NO_JAVA").is_some()
    {
        // Nothing to load: the crate is empty off Android, and SS2_NO_JAVA asked for no picker.
        fs::write(&dex, []).expect("write the empty dex");
        return;
    }
    match build(&out) {
        Ok(built) => {
            fs::copy(&built, &dex).expect("copy the dex");
        }
        Err(reason) => {
            panic!(
                "cannot compile the Java helper of the game-data import: {reason}\n\
                 (needs a JDK and the Android SDK, see docs/ANDROID.md; SS2_NO_JAVA=1 builds without the folder picker)"
            );
        }
    }
}

/// The static methods `src/report.rs` calls ([`EXPECTED`] has those of `src/import.rs`).
const EXPECTED_REPORTS: [(&str, &str); 5] = [
    ("phone", "()Ljava/lang/String;"),
    ("lastEnd", "(Landroid/content/Context;)Ljava/lang/String;"),
    ("lastTrace", "(Landroid/content/Context;)[B"),
    (
        "show",
        "(Landroid/app/Activity;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
    ),
    ("showing", "()Z"),
];

/// The static methods `src/import.rs` calls, as (name, JNI descriptor). The build checks the compiled class against this
/// list with `javap`, so a change on one side only fails here and not on a phone. Keep it in step with the `helper!` calls.
const EXPECTED: [(&str, &str); 12] = [
    ("startPick", "(Landroid/app/Activity;)Ljava/lang/String;"),
    ("pollPick", "()Ljava/lang/String;"),
    (
        "persistedTree",
        "(Landroid/content/Context;)Ljava/lang/String;",
    ),
    (
        "rootInfo",
        "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;",
    ),
    (
        "list",
        "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
    ),
    (
        "open",
        "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)J",
    ),
    ("read", "(J[BI)I"),
    ("close", "(J)V"),
    ("lastError", "()Ljava/lang/String;"),
    ("freeSpace", "(Ljava/lang/String;)J"),
    ("hasAllFilesAccess", "(Landroid/content/Context;)Z"),
    (
        "requestAllFilesAccess",
        "(Landroid/app/Activity;)Ljava/lang/String;",
    ),
];

/// The class `src/import.rs` loads (`HELPER_CLASS` there).
const HELPER_CLASS: &str = "io.github.ihorihorevych.ss2rs.Importer";
/// The class `src/report.rs` loads (`CLASS` there).
const REPORTS_CLASS: &str = "io.github.ihorihorevych.ss2rs.Reports";

fn tool(name: &str, windows_ext: &str) -> String {
    if cfg!(windows) {
        format!("{name}{windows_ext}")
    } else {
        name.to_owned()
    }
}

/// The highest `android-<n>` platform folder with an `android.jar`, at least API 26.
fn android_jar(sdk: &Path) -> Result<PathBuf, String> {
    let mut best: Option<(u32, PathBuf)> = None;
    let platforms = sdk.join("platforms");
    for entry in fs::read_dir(&platforms)
        .map_err(|e| format!("cannot read {}: {e}", platforms.display()))?
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(api) = name
            .strip_prefix("android-")
            .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit()).next())
            .and_then(|digits| digits.parse::<u32>().ok())
        else {
            continue;
        };
        let jar = entry.path().join("android.jar");
        if api >= 26 && jar.is_file() && best.as_ref().is_none_or(|(b, _)| api > *b) {
            best = Some((api, jar));
        }
    }
    best.map(|(_, jar)| jar).ok_or_else(|| {
        format!(
            "no platform (android-26 or newer) with an android.jar in {}",
            platforms.display()
        )
    })
}

/// `d8` of the newest build-tools folder that has one.
fn d8(sdk: &Path) -> Result<PathBuf, String> {
    let mut found: Vec<(Vec<u32>, PathBuf)> = Vec::new();
    let tools = sdk.join("build-tools");
    for entry in fs::read_dir(&tools)
        .map_err(|e| format!("cannot read {}: {e}", tools.display()))?
        .flatten()
    {
        let version: Vec<u32> = entry
            .file_name()
            .to_string_lossy()
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|p| p.parse().ok())
            .collect();
        let exe = entry.path().join(tool("d8", ".bat"));
        if exe.is_file() {
            found.push((version, exe));
        }
    }
    found.sort();
    found
        .pop()
        .map(|(_, exe)| exe)
        .ok_or_else(|| format!("no d8 in any build-tools folder of {}", tools.display()))
}

fn run(command: &mut Command) -> Result<(), String> {
    let shown = format!("{command:?}");
    let output = command
        .output()
        .map_err(|e| format!("cannot run {shown}: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{shown} failed ({}):\n{}{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

fn build(out: &Path) -> Result<PathBuf, String> {
    let sdk = env::var_os("ANDROID_HOME")
        .or_else(|| env::var_os("ANDROID_SDK_ROOT"))
        .map(PathBuf::from)
        .ok_or("ANDROID_HOME is not set")?;
    let jar = android_jar(&sdk)?;
    let d8 = d8(&sdk)?;
    let javac = env::var_os("JAVA_HOME")
        .map(|home| PathBuf::from(home).join("bin").join(tool("javac", ".exe")))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(tool("javac", ".exe")));
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let mut sources = Vec::new();
    collect(&manifest.join("java"), "java", &mut sources);
    if sources.is_empty() {
        return Err("no Java sources in java/".into());
    }
    let classes = out.join("java-classes");
    let dex_dir = out.join("java-dex");
    for dir in [&classes, &dex_dir] {
        let _ = fs::remove_dir_all(dir);
        fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    run(Command::new(&javac)
        .args([
            "--release",
            "11",
            "-Xlint:-deprecation",
            "-encoding",
            "UTF-8",
            "-classpath",
        ])
        .arg(&jar)
        .arg("-d")
        .arg(&classes)
        .args(&sources))?;
    check_class(&javac, &classes, HELPER_CLASS, &EXPECTED)?;
    check_class(&javac, &classes, REPORTS_CLASS, &EXPECTED_REPORTS)?;
    let mut class_files = Vec::new();
    collect(&classes, "class", &mut class_files);
    run(Command::new(&d8)
        .args(["--min-api", "26", "--lib"])
        .arg(&jar)
        .arg("--output")
        .arg(&dex_dir)
        .args(&class_files))?;
    let dex = dex_dir.join("classes.dex");
    if dex.is_file() {
        Ok(dex)
    } else {
        Err(format!(
            "d8 produced no classes.dex in {}",
            dex_dir.display()
        ))
    }
}

/// Check with `javap` that `class` has every method of `expected`, public and static.
fn check_class(
    javac: &Path,
    classes: &Path,
    class: &str,
    expected: &[(&str, &str)],
) -> Result<(), String> {
    let javap = javac.with_file_name(tool("javap", ".exe"));
    let output = Command::new(&javap)
        .args(["-s", "-public", "-classpath"])
        .arg(classes)
        .arg(class)
        .output()
        .map_err(|e| format!("cannot run {}: {e}", javap.display()))?;
    if !output.status.success() {
        return Err(format!(
            "javap cannot read {class}: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let listing = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = listing.lines().map(str::trim).collect();
    for (name, descriptor) in expected {
        let found = lines.iter().enumerate().any(|(i, line)| {
            line.starts_with("public static ")
                && line.contains(&format!(" {name}("))
                && lines
                    .get(i + 1)
                    .is_some_and(|next| *next == format!("descriptor: {descriptor}"))
        });
        if !found {
            return Err(format!(
                "{class} has no public static {name} with the descriptor {descriptor}, which the Rust side calls"
            ));
        }
    }
    Ok(())
}

fn collect(dir: &Path, extension: &str, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect(&path, extension, out);
            } else if path.extension().is_some_and(|e| e == extension) {
                out.push(path);
            }
        }
    }
}
