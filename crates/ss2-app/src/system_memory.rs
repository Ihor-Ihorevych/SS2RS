//! How much main memory the machine has free (T03-110).
//!
//! The game's answer to a large allocation that fails is the standard library's: it ends without a word. A PC with 4 GB and Windows
//! on it can be short of what a level takes, and the player would see the window vanish. This asks the system once at the start, on a
//! thread of its own (the answer is ready long before a level is chosen), keeps the answer for the log and for one sentence over the
//! list of levels when the free memory is less than the most a level takes, and starts nothing else: no new dependency, no `unsafe`.
//!
//! Linux and Android read `/proc/meminfo`. Windows asks PowerShell (the .NET `ComputerInfo`, whose available memory counts what the system would give back
//! from its caches, about a quarter of a second, on its thread). Another system, or an answer that cannot be read, is `None`: no sentence is shown for it.

use std::sync::OnceLock;

/// The most main memory a level took in the measurement of `docs/PERF_BUDGETS.md` 5.13 at the highest tier (the process's private
/// bytes, the driver's included, 1.4 GB at the most) with a margin, in MiB: the free memory under it is said out loud.
pub(crate) const LEVEL_NEEDS_MIB: u64 = 1536;

/// What the system says of its memory, in MiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SystemMemory {
    /// All the memory the system can give programs.
    pub total_mib: u64,
    /// What is free now (and what the system would give back from its caches).
    pub available_mib: u64,
}

static PROBE: OnceLock<Option<SystemMemory>> = OnceLock::new();

/// Ask the system, once, on a thread of its own. Calling it again does nothing.
pub(crate) fn start_probe() {
    if PROBE.get().is_some() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("memory probe".into())
        .spawn(|| {
            let found = read();
            match found {
                Some(m) => tracing::info!(
                    total_mib = m.total_mib,
                    available_mib = m.available_mib,
                    "main memory of this computer"
                ),
                None => tracing::info!("the system does not say how much main memory is free"),
            }
            let _ = PROBE.set(found);
        });
    if spawned.is_err() {
        let _ = PROBE.set(None);
    }
}

/// What the probe found; `None` while it is still asking and when the system does not say.
pub(crate) fn known() -> Option<SystemMemory> {
    PROBE.get().copied().flatten()
}

/// The sentence over the list of levels when the free memory is less than a level can take, `None` when there is enough or it is not
/// known.
pub(crate) fn shortage_note(memory: Option<SystemMemory>) -> Option<String> {
    let m = memory?;
    (m.available_mib < LEVEL_NEEDS_MIB).then(|| {
        format!(
            "Only {} MB of memory is free; a level takes up to {} MB. Close other programs or set the quality to Low.",
            m.available_mib, LEVEL_NEEDS_MIB
        )
    })
}

/// `/proc/meminfo`: `MemTotal` and `MemAvailable` in kiB.
#[cfg(any(target_os = "linux", target_os = "android", test))]
fn parse_meminfo(text: &str) -> Option<SystemMemory> {
    let kib = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
            .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
    };
    Some(SystemMemory {
        total_mib: kib("MemTotal")? / 1024,
        available_mib: kib("MemAvailable")? / 1024,
    })
}

/// The line the PowerShell command prints: the total and the free memory in kiB.
#[cfg(any(windows, test))]
fn parse_cim(text: &str) -> Option<SystemMemory> {
    let mut numbers = text
        .split_whitespace()
        .filter_map(|s| s.parse::<u64>().ok());
    let (total, free) = (numbers.next()?, numbers.next()?);
    (total > 0).then_some(SystemMemory {
        total_mib: total / 1024,
        available_mib: free / 1024,
    })
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn read() -> Option<SystemMemory> {
    parse_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

#[cfg(windows)]
fn read() -> Option<SystemMemory> {
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;
    let root = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("windir"))?;
    let program =
        std::path::Path::new(&root).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    if !program.is_file() {
        return None;
    }
    let out = std::process::Command::new(program)
        .args([
            "-NoProfile",
            "-Command",
            "Add-Type -AssemblyName Microsoft.VisualBasic; $c = New-Object Microsoft.VisualBasic.Devices.ComputerInfo; '{0} {1}' -f [int64]($c.TotalPhysicalMemory / 1024), [int64]($c.AvailablePhysicalMemory / 1024)",
        ])
        .creation_flags(NO_WINDOW)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| parse_cim(&String::from_utf8_lossy(&out.stdout)))
        .flatten()
}

#[cfg(not(any(windows, target_os = "linux", target_os = "android")))]
fn read() -> Option<SystemMemory> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_says_its_memory_in_kib() {
        let text = "MemTotal:        3984132 kB\nMemFree:          212340 kB\nMemAvailable:    1536000 kB\nBuffers: 1 kB\n";
        assert_eq!(
            parse_meminfo(text),
            Some(SystemMemory {
                total_mib: 3890,
                available_mib: 1500
            })
        );
        assert_eq!(parse_meminfo("MemTotal: 1 kB\n"), None);
        assert_eq!(parse_meminfo(""), None);
    }

    #[test]
    fn windows_says_it_in_one_line() {
        assert_eq!(
            parse_cim("4087808 1048576\r\n"),
            Some(SystemMemory {
                total_mib: 3992,
                available_mib: 1024
            })
        );
        assert_eq!(parse_cim("nothing"), None);
        assert_eq!(parse_cim("0 0"), None);
    }

    /// The real question, asked of the system the test runs on (PowerShell is part of Windows).
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn the_system_this_runs_on_says_how_much_memory_it_has() {
        let m = read().expect("the system says its memory");
        assert!(m.total_mib >= 256, "{m:?}");
        assert!(
            m.available_mib > 0 && m.available_mib <= m.total_mib,
            "{m:?}"
        );
    }

    #[test]
    fn a_computer_short_of_memory_is_told_so_and_one_with_enough_is_not() {
        let short = SystemMemory {
            total_mib: 4096,
            available_mib: 700,
        };
        let note = shortage_note(Some(short)).expect("a sentence");
        assert!(note.contains("700") && note.contains("Low"), "{note}");
        assert!(
            note.len() <= 110,
            "it has to fit over the list: {}",
            note.len()
        );
        let enough = SystemMemory {
            total_mib: 16384,
            available_mib: 9000,
        };
        assert_eq!(shortage_note(Some(enough)), None);
        assert_eq!(shortage_note(None), None, "a system that does not say");
    }
}
