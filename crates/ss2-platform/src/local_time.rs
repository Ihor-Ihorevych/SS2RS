//! How far the player's clock was from UTC at a given moment (T10-053), for the dates the menus show. The offset
//! is that of the date asked about, not of today: a save made in summer keeps summer time when read in winter.
//! Windows only so far; elsewhere the answer is `None` and dates stay in UTC.

use std::time::SystemTime;

/// Seconds to add to UTC to get the local time at `at`; `None` where the platform does not say.
pub fn utc_offset_seconds(at: SystemTime) -> Option<i32> {
    #[cfg(windows)]
    {
        win32::offset(at, None)
    }
    #[cfg(not(windows))]
    {
        let _ = at;
        None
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
