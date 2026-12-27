//! How far the player's clock was from UTC at a given moment (T10-053), for the dates the menus show. The offset
//! is that of the date asked about, not of today: a save made in summer keeps summer time when read in winter.
//! Windows and Android are asked; on Linux and macOS the system's zone file is read (`zone_file`, T10-175). Where there is no
//! answer dates stay in UTC.

use std::time::SystemTime;

/// Seconds to add to UTC to get the local time at `at`; `None` where the platform does not say.
pub fn utc_offset_seconds(at: SystemTime) -> Option<i32> {
    #[cfg(windows)]
    {
        win32::offset(at, None)
    }
    #[cfg(target_os = "android")]
    {
        crate::system_ui::system_ui()?.utc_offset_seconds(at)
    }
    #[cfg(all(unix, not(target_os = "android")))]
    {
        let at = at.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
        unix::offset(std::env::var("TZ").ok().as_deref(), at.try_into().ok()?)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = at;
        None
    }
}

#[cfg(all(unix, not(target_os = "android")))]
mod unix {
    use crate::zone_file::{offset_by_rule, offset_in};

    /// The offset at `at` in the zone the variable `TZ` names, or without one in that of the system.
    pub(super) fn offset(zone: Option<&str>, at: i64) -> Option<i32> {
        let Some(zone) = zone else {
            return offset_in(&std::fs::read("/etc/localtime").ok()?, at);
        };
        let zone = zone.strip_prefix(':').unwrap_or(zone);
        if zone.is_empty() {
            return Some(0);
        }
        // The path of a file, or its place below the folder of all zones (`join` takes a whole path as it is), or a rule.
        std::fs::read(std::path::Path::new("/usr/share/zoneinfo").join(zone))
            .ok()
            .and_then(|file| offset_in(&file, at))
            .or_else(|| offset_by_rule(zone, at))
    }

    #[cfg(test)]
    mod tests {
        use std::process::Command;

        use super::*;

        /// The answers of the system's own `date`, for a spread of zones and years.
        #[test]
        fn the_offsets_are_those_of_the_date_command() {
            let mut compared = 0;
            for zone in [
                "Europe/Kyiv",
                "Europe/Berlin",
                "Europe/Dublin",
                "Europe/Moscow",
                "America/New_York",
                "America/St_Johns",
                "Asia/Kathmandu",
                "Asia/Tokyo",
                "Australia/Sydney",
                "Africa/Casablanca",
                "UTC",
                "EST5EDT,M3.2.0,M11.1.0",
            ] {
                let is_rule = zone.contains(',');
                if !is_rule
                    && !std::path::Path::new("/usr/share/zoneinfo")
                        .join(zone)
                        .exists()
                {
                    continue;
                }
                // Every 700 days or so from 1990 to 2040. The `date` of macOS is asked from 2016 on: before, where a country has
                // changed its standard time since, it puts today's number beside that day's name ("+0200 MSK").
                let first = if cfg!(target_os = "macos") { 14 } else { 0 };
                for i in first..26 {
                    let at = 631_200_000 + i * 60_500_000;
                    let mut date = Command::new("date");
                    if cfg!(target_os = "macos") {
                        date.args(["-r", &at.to_string()]);
                    } else {
                        date.args(["-d", &format!("@{at}")]);
                    }
                    let out = date.arg("+%z").env("TZ", zone).output();
                    let out = out.expect("there is a date command").stdout;
                    let n: i32 = String::from_utf8_lossy(&out).trim().parse().expect("+0200");
                    let theirs = (n / 100) * 3600 + (n % 100) * 60;
                    assert_eq!(offset(Some(zone), at), Some(theirs), "{zone} at {at}");
                    compared += 1;
                }
            }
            println!("{compared} offsets compared");
        }

        #[test]
        fn the_system_has_a_zone_or_none() {
            // A machine without the file is one that counts in UTC.
            let there = std::path::Path::new("/etc/localtime").exists();
            assert_eq!(offset(None, 1_784_116_800).is_some(), there);
            assert_eq!(offset(Some(""), 0), Some(0));
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win32 {
    use std::time::{SystemTime, UNIX_EPOCH};

    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{
        FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
        SystemTimeToTzSpecificLocalTimeEx, TIME_ZONE_INFORMATION,
    };

    /// Seconds from 1601, where Windows counts file times from, to 1970.
    const EPOCH_1601: u64 = 11_644_473_600;
    /// File time ticks in a second.
    const TICKS: u64 = 10_000_000;

    /// The offset at `at` in `zone`, or in the zone the system is set to, with that zone's rules for that year.
    pub(super) fn offset(at: SystemTime, zone: Option<&TIME_ZONE_INFORMATION>) -> Option<i32> {
        let secs = at.duration_since(UNIX_EPOCH).ok()?.as_secs();
        let ticks = secs.checked_add(EPOCH_1601)?.checked_mul(TICKS)?;
        let utc_file = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut utc = SYSTEMTIME::default();
        let mut local = SYSTEMTIME::default();
        let mut local_file = FILETIME::default();
        // SAFETY: every pointer is to a value of this function (or the caller's `zone`) that outlives the call; a
        // null zone asks for the one the system is set to.
        let done = unsafe {
            FileTimeToSystemTime(&utc_file, &mut utc) != 0
                && match zone {
                    Some(zone) => SystemTimeToTzSpecificLocalTime(zone, &utc, &mut local) != 0,
                    None => {
                        SystemTimeToTzSpecificLocalTimeEx(std::ptr::null(), &utc, &mut local) != 0
                    }
                }
                && SystemTimeToFileTime(&local, &mut local_file) != 0
        };
        if !done {
            return None;
        }
        let local_ticks =
            u64::from(local_file.dwHighDateTime) << 32 | u64::from(local_file.dwLowDateTime);
        i32::try_from(local_ticks as i64 / TICKS as i64 - ticks as i64 / TICKS as i64).ok()
    }

    #[cfg(test)]
    mod tests {
        use std::time::Duration;

        use super::*;

        /// The rule "the last Sunday of `month` at `hour`".
        fn last_sunday(month: u16, hour: u16) -> SYSTEMTIME {
            SYSTEMTIME {
                wMonth: month,
                wDay: 5,
                wHour: hour,
                ..SYSTEMTIME::default()
            }
        }

        #[test]
        fn each_date_has_its_own_offset() {
            // Central Europe's rules, whatever zone this machine is in.
            let zone = TIME_ZONE_INFORMATION {
                Bias: -60,
                StandardDate: last_sunday(10, 3),
                DaylightDate: last_sunday(3, 2),
                DaylightBias: -60,
                ..TIME_ZONE_INFORMATION::default()
            };
            let at = |secs| UNIX_EPOCH + Duration::from_secs(secs);
            // 2026-01-15 and 2026-07-15, 12:00 UTC.
            assert_eq!(offset(at(1_768_478_400), Some(&zone)), Some(3600));
            assert_eq!(offset(at(1_784_116_800), Some(&zone)), Some(7200));
            // And the machine's own zone answers something no further than a day away.
            assert!(offset(at(1_784_116_800), None).is_some_and(|o| o.abs() <= 86_400));
        }
    }
}
