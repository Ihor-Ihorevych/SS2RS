use super::*;

/// 2026-01-15 and 2026-07-15, 12:00 UTC.
const WINTER: i64 = 1_768_478_400;
const SUMMER: i64 = 1_784_116_800;
const KYIV: &str = "EET-2EEST,M3.5.0/3,M10.5.0/4";

/// A zone file of `version` with the changes `(when, kind)`, the kinds `(offset, summer)` and the closing rule.
fn file(version: u8, changes: &[(i64, u8)], kinds: &[(i32, bool)], rule: &str) -> Vec<u8> {
    let block = |wide: bool| {
        let mut out = b"TZif".to_vec();
        out.push(version);
        out.extend([0; 15]);
        // One leap second, so that the lists after the names are not all empty.
        for n in [0, 0, 1, changes.len(), kinds.len(), 4] {
            out.extend((n as u32).to_be_bytes());
        }
        for (when, _) in changes {
            if wide {
                out.extend(when.to_be_bytes());
            } else {
                out.extend((*when as i32).to_be_bytes());
            }
        }
        out.extend(changes.iter().map(|(_, kind)| *kind));
        for (offset, summer) in kinds {
            out.extend(offset.to_be_bytes());
            out.extend([u8::from(*summer), 0]);
        }
        out.extend(b"XYZ\0");
        out.extend(vec![0; if wide { 12 } else { 8 }]);
        out
    };
    let mut out = block(false);
    if version >= b'2' {
        out.extend(block(true));
        out.extend(format!("\n{rule}\n").bytes());
    }
    out
}

#[test]
fn a_file_answers_from_its_list_and_then_from_its_rule() {
    let kinds = [(7324, false), (7200, false), (10800, true)];
    // The change to 1924 (before what 4 bytes and no sign can hold), one into summer time and back out of it.
    let changes = [(-1_441_159_324, 1), (1_143_334_800, 2), (1_162_083_600, 1)];
    let new = file(b'2', &changes, &kinds, KYIV);
    for (at, offset) in [
        (-2_000_000_000, 7324),
        (0, 7200),
        (1_143_334_799, 7200),
        (1_143_334_800, 10800),
        (1_162_083_599, 10800),
        (WINTER, 7200),
        (SUMMER, 10800),
    ] {
        assert_eq!(offset_in(&new, at), Some(offset), "at {at}");
    }
    // Without a rule the last change holds, in the old form too.
    assert_eq!(
        offset_in(&file(b'2', &changes, &kinds, ""), SUMMER),
        Some(7200)
    );
    let old = file(0, &changes, &kinds, "");
    assert_eq!(offset_in(&old, 1_150_000_000), Some(10800));
    assert_eq!(offset_in(&old, SUMMER), Some(7200));
}

#[test]
fn a_damaged_file_is_no_zone_and_nothing_worse() {
    let whole = file(b'2', &[(0, 1)], &[(0, false), (3600, true)], KYIV);
    for end in 0..whole.len() {
        let _ = offset_in(&whole[..end], SUMMER);
    }
    for i in 0..whole.len() {
        for value in [0, 1, 0x7f, 0xff] {
            let mut bad = whole.clone();
            bad[i] = value;
            let _ = offset_in(&bad, SUMMER);
        }
    }
    assert_eq!(offset_in(b"", 0), None);
    assert_eq!(offset_in(b"not a zone", 0), None);
}

#[test]
fn a_rule_knows_summer_time_on_both_halves_of_the_earth() {
    let both = |rule| (offset_by_rule(rule, WINTER), offset_by_rule(rule, SUMMER));
    let hours = |a: i32, b: i32| (Some(a * 3600), Some(b * 3600));
    assert_eq!(both("UTC0"), hours(0, 0));
    assert_eq!(both(KYIV), hours(2, 3));
    assert_eq!(both("EST5EDT,M3.2.0,M11.1.0"), hours(-5, -4));
    assert_eq!(both("EST5EDT"), hours(-5, -4));
    assert_eq!(both("AEST-10AEDT,M10.1.0,M4.1.0/3"), hours(11, 10));
    // Ireland's standard time is that of summer.
    assert_eq!(both("IST-1GMT0,M10.5.0,M3.5.0/1"), hours(0, 1));
    assert_eq!(both("<-02>2<-01>,M3.5.0/-1,M10.5.0/0"), hours(-2, -1));
    assert_eq!(both("<+0545>-5:45"), (Some(20_700), Some(20_700)));
    // By the number of the day: 60 is 1 March with a J, and 29 February or 1 March without.
    assert_eq!(both("AAA0BBB,J60,J300"), hours(0, 1));
    assert_eq!(both("AAA0BBB,59,300"), hours(0, 1));
    for wrong in [
        "",
        "E",
        "EET",
        "EET-2EEST,M3.5.0",
        "EET-2EEST,M13.5.0,M1.1.0",
        "EET-2EEST,x,y",
        "<EET",
        "EET999",
    ] {
        assert_eq!(offset_by_rule(wrong, SUMMER), None, "{wrong:?}");
    }
}

#[test]
fn the_clock_changes_in_the_right_second() {
    // 2026-03-29 01:00 UTC and 2026-10-25 01:00 UTC.
    for (at, before, after) in [(1_774_746_000, 7200, 10800), (1_792_890_000, 10800, 7200)] {
        assert_eq!(offset_by_rule(KYIV, at - 1), Some(before));
        assert_eq!(offset_by_rule(KYIV, at), Some(after));
    }
    // A leap year: 2028-02-29 is the day before 1 March.
    let leap = 1_835_395_200;
    assert_eq!(offset_by_rule("AAA0BBB,J60/0,J300", leap), Some(0));
    assert_eq!(offset_by_rule("AAA0BBB,59/0,300", leap), Some(3600));
}

#[test]
fn days_and_years_are_counted_right() {
    assert_eq!(day_number(1970, 1), 0);
    assert_eq!(day_number(2000, 3), 11_017);
    assert_eq!(day_number(1969, 12), -31);
    for (year, day) in [(1970, 0), (1969, -1), (2024, 19_723), (2023, 19_722)] {
        assert_eq!(year_of(day), year, "day {day}");
    }
}
