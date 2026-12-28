//! How much memory a graphics card has to itself (T04-157).
//!
//! wgpu 30 says nothing of it: `AdapterInfo` has a name, ids, a kind and a driver, the limits are about sizes of single objects, and the
//! allocator's report counts what this program asked for. The size of the memory (and what of it is free) is in the operating system's
//! hands: DXGI on Windows, which the library keeps to itself, and the driver on Linux. This reads what the system keeps in files and
//! the registry, without a new dependency and without `unsafe`, and answers `None` when it cannot tell (a driver that does not write it,
//! another system) and for every adapter that is not a discrete card. A chip that shares the main memory (an integrated one, an AMD
//! APU, the Steam Deck) is never asked, because what the system writes for it is only the slice set aside at start (often 512 MiB)
//! and it may use the main memory beyond it: a number would hold its textures back for nothing. `None` is not "little": the caller
//! keeps its safe rule.

/// The environment variable that says how many MiB the card has (a diagnostic, T04-157): the first start's tier and the room for a
/// level's textures follow it, to see what a card with 1 GiB or 2 GiB would be given while sitting at a bigger one.
pub const PRETEND_ENV: &str = "SS2_VIDEO_MEMORY_MIB";

/// The dedicated memory in bytes of the adapter called `name` whose PCI bus id is `bus_id` (as wgpu spells it, possibly empty).
/// `discrete` is whether the library calls it a discrete card; any other kind has none to name (and no program is started for it).
/// `PRETEND_ENV` answers first, for every kind.
pub(crate) fn dedicated_bytes(name: &str, bus_id: &str, discrete: bool) -> Option<u64> {
    if let Some(mib) = std::env::var(PRETEND_ENV)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|mib| *mib > 0)
    {
        return Some(mib << 20);
    }
    let _ = (name, bus_id);
    if !discrete {
        return None;
    }
    #[cfg(windows)]
    {
        return windows(name);
    }
    #[cfg(target_os = "linux")]
    {
        return linux(bus_id);
    }
    #[allow(unreachable_code)]
    None
}

/// The program that reads the registry, by its full path under the system folder so that a file of that name beside the game or in
/// the working folder is never run (`None` when the system folder is not known).
#[cfg(windows)]
fn reg_exe() -> Option<std::path::PathBuf> {
    let root = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("windir"))?;
    let path = std::path::Path::new(&root).join(r"System32\reg.exe");
    path.is_file().then_some(path)
}

/// The two listings of the display adapters' class, asked at the same time (each is a program started and takes about 17 ms on
/// the development machine, so both together cost about 20 ms, once at start, and only for a discrete card).
#[cfg(windows)]
fn windows(name: &str) -> Option<u64> {
    use std::os::windows::process::CommandExt;
    /// The class of display adapters; a card writes its memory under the key of its number.
    const CLASS: &str =
        r"HKLM\SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    const NO_WINDOW: u32 = 0x0800_0000;
    let program = reg_exe()?;
    let ask = |value: &str| {
        let out = std::process::Command::new(&program)
            .args(["query", CLASS, "/s", "/v", value])
            .creation_flags(NO_WINDOW)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let (names, sizes) = std::thread::scope(|scope| {
        let sizes = scope.spawn(|| ask("HardwareInformation.qwMemorySize"));
        let names = ask("DriverDesc");
        (names, sizes.join().ok().flatten())
    });
    from_registry(&names?, &sizes?, name)
}

#[cfg(target_os = "linux")]
fn linux(bus_id: &str) -> Option<u64> {
    // The amdgpu driver writes it; others do not.
    let id = bus_id.trim();
    if id.is_empty() || id.contains('/') || id.contains("..") {
        return None;
    }
    std::fs::read_to_string(format!("/sys/bus/pci/devices/{id}/mem_info_vram_total"))
        .ok()?
        .trim()
        .parse()
        .ok()
        .filter(|bytes: &u64| *bytes > 0)
}

/// The values of `reg query <key> /s /v <name>`: each card's key (its last part) and the data of the value.
#[cfg(any(windows, test))]
fn values(listing: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut key = String::new();
    for line in listing.lines() {
        if line.starts_with("HKEY_") {
            key = line.trim().rsplit('\\').next().unwrap_or("").to_owned();
        } else if line.starts_with(' ') && !key.is_empty() {
            let Some((_, rest)) = line.trim().split_once(char::is_whitespace) else {
                continue;
            };
            let rest = rest.trim_start();
            let (kind, data) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
            out.push((key.clone(), kind.to_owned(), data.trim().to_owned()));
        }
    }
    out
}

/// The number a `REG_QWORD`, `REG_DWORD` (`0x...`) or `REG_BINARY` (bytes, least significant first) holds.
#[cfg(any(windows, test))]
fn number(kind: &str, data: &str) -> Option<u64> {
    match kind {
        "REG_QWORD" | "REG_DWORD" => u64::from_str_radix(data.trim().strip_prefix("0x")?, 16).ok(),
        "REG_BINARY" => {
            let digits = data.trim();
            if digits.is_empty() || !digits.len().is_multiple_of(2) || digits.len() > 16 {
                return None;
            }
            let mut value = 0u64;
            for i in 0..digits.len() / 2 {
                let byte = u8::from_str_radix(digits.get(i * 2..i * 2 + 2)?, 16).ok()?;
                value |= u64::from(byte) << (8 * i);
            }
            Some(value)
        }
        _ => None,
    }
}

/// The memory of the card called `name` from the two listings (`DriverDesc` of every card, and its memory size).
#[cfg(any(windows, test))]
pub(crate) fn from_registry(names: &str, sizes: &str, name: &str) -> Option<u64> {
    let name = name.trim().to_ascii_lowercase();
    let same = |desc: &str| {
        let desc = desc.trim().to_ascii_lowercase();
        !desc.is_empty() && (desc == name || name.contains(&desc) || desc.contains(&name))
    };
    let sizes = values(sizes);
    values(names)
        .into_iter()
        .filter(|(_, _, desc)| same(desc))
        .filter_map(|(key, _, _)| {
            sizes
                .iter()
                .find(|(k, _, _)| *k == key)
                .and_then(|(_, kind, data)| number(kind, data))
        })
        .filter(|bytes| *bytes > 0)
        .max()
}

const MIB: u64 = 1 << 20;

/// What the world's render targets take on the card (T04-157), from what the passes make: the depth, the weapon's depth and the
/// multisampled colour (4 bytes a sample each, the colour only with more than one sample), and 16 bytes a pixel of window for the
/// picture's own buffers, the smoothing and bloom copies and the refraction's crops, and 16 MiB of outlines. Measured with the
/// tool of `docs/PERF_BUDGETS.md` (1920 x 1080, 4 samples: 138 MiB made, this says 148).
pub fn targets_estimate(window: (u32, u32), render_scale: f32, samples: u32) -> u64 {
    let window_pixels = u64::from(window.0) * u64::from(window.1);
    let scale = f64::from(render_scale.clamp(0.5, 1.0));
    let world_pixels = (window_pixels as f64 * scale * scale) as u64;
    let samples = u64::from(samples.max(1));
    let per_sample = if samples > 1 { 12 } else { 8 };
    world_pixels * per_sample * samples + window_pixels * 16 + 16 * MIB
}

/// What the rest of the card holds beside the level's textures and the targets: the level's meshes and models, the interface's
/// pictures, the text. At most 125 MiB in every level measured (the interface is 91 MiB of it).
const OTHER: u64 = 160 * MIB;

/// How many bytes of a card with `video_memory` bytes the level's textures may take at a window of `window` pixels drawn at
/// `render_scale` with `samples` (T04-157): three quarters of the card (the desktop and other programs have the rest) less the
/// targets and `OTHER`, and never less than 32 MiB (a level with less is not a level).
pub fn texture_room(video_memory: u64, window: (u32, u32), render_scale: f32, samples: u32) -> u64 {
    (video_memory / 4 * 3)
        .saturating_sub(targets_estimate(window, render_scale, samples))
        .saturating_sub(OTHER)
        .max(32 * MIB)
}

/// The highest tier a card of `video_memory` bytes can play the whole game at at 1920 x 1080 (T04-157): the heaviest level takes
/// about 600 MiB at High, 300 at Medium (measured, `docs/PERF_BUDGETS.md`) and a quarter of the card is the desktop's.
pub fn highest_tier_for(video_memory: u64) -> ss2_render_api::quality::QualityTier {
    use ss2_render_api::quality::QualityTier;
    match video_memory / MIB {
        0..=383 => QualityTier::Low,
        384..=831 => QualityTier::Medium,
        _ => QualityTier::Ultra,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: &str = "\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0000\r\n    DriverDesc    REG_SZ    NVIDIA GeForce RTX 4050 Laptop GPU\r\n\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0001\r\n    DriverDesc    REG_SZ    Intel(R) UHD Graphics\r\n\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0002\r\n    DriverDesc    REG_SZ    AMD Radeon RX 580 Series\r\n\r\nEnd of search: 3 match(es) found.\r\n";
    const SIZES: &str = "\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0000\r\n    HardwareInformation.qwMemorySize    REG_QWORD    0x17fd00000\r\n\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\CurrentControlSet\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0002\r\n    HardwareInformation.qwMemorySize    REG_BINARY    0000004000000000\r\n\r\nEnd of search: 2 match(es) found.\r\n";

    #[test]
    fn the_registry_names_the_memory_of_a_discrete_card_and_nothing_of_a_shared_one() {
        assert_eq!(
            from_registry(NAMES, SIZES, "NVIDIA GeForce RTX 4050 Laptop GPU"),
            Some(0x1_7fd0_0000)
        );
        // An integrated chip has no memory of its own to name.
        assert_eq!(from_registry(NAMES, SIZES, "Intel(R) UHD Graphics"), None);
        // A driver that writes the size as bytes, least significant first: 00 00 00 40 is 1 GiB.
        assert_eq!(
            from_registry(NAMES, SIZES, "AMD Radeon RX 580 Series"),
            Some(1 << 30)
        );
        assert_eq!(number("REG_BINARY", "zz"), None);
        assert_eq!(number("REG_DWORD", "0x40000000"), Some(1 << 30));
        assert_eq!(from_registry(NAMES, SIZES, "Something Else"), None);
        assert_eq!(from_registry("", "", "x"), None);
    }

    #[test]
    fn a_chip_that_shares_the_main_memory_is_not_asked_and_has_no_number() {
        // Neither a program is started nor a file read for any kind but a discrete card, whatever the system writes for it.
        assert_eq!(
            dedicated_bytes("AMD Radeon Graphics", "0000:05:00.0", false),
            None
        );
        assert_eq!(dedicated_bytes("Intel(R) UHD Graphics", "", false), None);
        // The variable that pretends answers for every kind.
        // (Not set in the tests: an assertion on it would race with the others that read the environment.)
    }

    #[test]
    fn the_rooms_follow_the_measured_levels() {
        let hd = (1920, 1080);
        // The heaviest level at 1080p took 598 MiB at High with 4 samples: its textures 290, the targets 138, the rest 125.
        let estimate = targets_estimate(hd, 1.0, 4) / MIB;
        assert!((140..=160).contains(&estimate), "{estimate}");
        // A 2 GiB card: room for all of the 290 MiB; a 1 GiB card too; a 512 MiB card has to shrink them.
        assert!(texture_room(2048 * MIB, hd, 1.0, 4) > 290 * MIB);
        assert!(texture_room(1024 * MIB, hd, 1.0, 4) > 290 * MIB);
        assert!(texture_room(512 * MIB, hd, 1.0, 4) < 290 * MIB);
        // At 4K with 4 samples the targets are four times the size.
        assert!(
            targets_estimate((3840, 2160), 1.0, 4) > 4 * targets_estimate(hd, 1.0, 4) - 64 * MIB
        );
        // Never nothing.
        assert_eq!(texture_room(64 * MIB, (3840, 2160), 1.0, 4), 32 * MIB);
    }

    #[test]
    fn a_small_card_starts_on_a_lower_tier() {
        use ss2_render_api::quality::QualityTier::*;
        assert_eq!(highest_tier_for(256 * MIB), Low);
        assert_eq!(highest_tier_for(512 * MIB), Medium);
        assert_eq!(highest_tier_for(768 * MIB), Medium);
        assert_eq!(highest_tier_for(1024 * MIB), Ultra);
        assert_eq!(highest_tier_for(6 << 30), Ultra);
    }
}
