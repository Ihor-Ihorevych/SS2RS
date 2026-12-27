//! The time zone files of Linux and macOS (T10-175): TZif, RFC 9636, and the rule in the form of the `TZ` variable that
//! ends one. A file lists the changes of the clock up to some year; the rule goes on from there.

/// Seconds in a day.
const DAY: i64 = 86_400;

/// The seconds to add to UTC at `at` (seconds since 1970) by the zone file `file`; `None` when it is not one.
pub(crate) fn offset_in(file: &[u8], at: i64) -> Option<i32> {
    let first = Block::read(file, 4)?;
    if file[4] < b'2' {
        return first.offset(at);
    }
    // From version 2 on the same again follows with times of 8 bytes, and then the rule between two line ends.
    let rest = file.get(first.length..)?;
    let block = Block::read(rest, 8)?;
    let rule = rest
        .get(block.length..)
        .and_then(|end| end.strip_prefix(b"\n"))
        .and_then(|end| end.split(|b| *b == b'\n').next())
        .and_then(|rule| std::str::from_utf8(rule).ok())
        .unwrap_or_default();
    if block.changes_after(at) || rule.is_empty() {
        block.offset(at)
    } else {
        offset_by_rule(rule, at)
    }
}

/// One header of a zone file and the lists after it.
struct Block<'a> {
    /// When the clock changes, `width` bytes each, and to which of `kinds`.
    times: &'a [u8],
    to: &'a [u8],
    /// Six bytes each: the seconds to add to UTC, whether that is summer time, and the place of its name.
    kinds: &'a [u8],
    width: usize,
    /// The bytes of all of it.
    length: usize,
}

impl<'a> Block<'a> {
    fn read(bytes: &'a [u8], width: usize) -> Option<Self> {
        const HEADER: usize = 44;
        if !bytes.starts_with(b"TZif") {
            return None;
        }
        let count = |i: usize| -> Option<usize> {
            let at = 20 + 4 * i;
            let four: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
            usize::try_from(u32::from_be_bytes(four)).ok()
        };
        let [ut, standard, leaps, times, kinds, names] = [
            count(0)?,
            count(1)?,
            count(2)?,
            count(3)?,
            count(4)?,
            count(5)?,
        ];
        let mut end = HEADER;
        let mut take = |items: usize, size: usize| -> Option<&'a [u8]> {
            let start = end;
            end = start.checked_add(items.checked_mul(size)?)?;
            bytes.get(start..end)
        };
        let (times, to) = (take(times, width)?, take(times, 1)?);
        let kinds = take(kinds, 6)?;
        take(names, 1)?;
        take(leaps, width + 4)?;
        take(standard, 1)?;
        take(ut, 1)?;
        Some(Self {
            times,
            to,
            kinds,
            width,
            length: end,
        })
    }

    fn time(&self, i: usize) -> Option<i64> {
        let bytes = self.times.get(i * self.width..(i + 1) * self.width)?;
        // The sign is in the first byte.
        let sign = if bytes[0] < 0x80 { 0 } else { -1 };
        Some(bytes.iter().fold(sign, |n, b| n << 8 | i64::from(*b)))
    }

    /// How many changes were at `at` or before.
    fn past(&self, at: i64) -> usize {
        (0..self.to.len())
            .take_while(|i| self.time(*i).is_some_and(|t| t <= at))
            .count()
    }

    fn changes_after(&self, at: i64) -> bool {
        self.past(at) < self.to.len()
    }

    fn offset(&self, at: i64) -> Option<i32> {
        // Before the first change the first kind holds.
        let kind = match self.past(at) {
            0 => 0,
            n => usize::from(self.to[n - 1]),
        };
        let four = self.kinds.get(kind * 6..kind * 6 + 4)?;
        Some(i32::from_be_bytes(four.try_into().ok()?))
    }
}

/// The seconds to add to UTC at `at` by a rule like `EET-2EEST,M3.5.0/3,M10.5.0/4`: the name and the offset (west is positive) of
/// standard time, then those of summer time with the days it begins and ends on.
pub(crate) fn offset_by_rule(rule: &str, at: i64) -> Option<i32> {
    let mut rest = rule;
    name(&mut rest)?;
    let standard = -time(&mut rest)?;
    if rest.is_empty() {
        return i32::try_from(standard).ok();
    }
    name(&mut rest)?;
    let summer = if rest.is_empty() || rest.starts_with(',') {
        standard + 3600
    } else {
        -time(&mut rest)?
    };
    // A rule that names summer time and no days means those of the United States.
    let days = match rest {
        "" => "M3.2.0,M11.1.0",
        _ => rest.strip_prefix(',')?,
    };
    let (begin, end) = days.split_once(',')?;
    let year = year_of((at + standard).div_euclid(DAY));
    let begin = moment(begin, year)? - standard;
    let end = moment(end, year)? - summer;
    let is_summer = if begin < end {
        (begin..end).contains(&at)
    } else {
        !(end..begin).contains(&at)
    };
    i32::try_from(if is_summer { summer } else { standard }).ok()
}

/// Take a zone's name off the front: letters, or anything between `<` and `>`.
fn name(rest: &mut &str) -> Option<()> {
    let end = match rest.strip_prefix('<') {
        Some(inner) => inner.find('>')? + 2,
        None => rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len()),
    };
    *rest = &rest[end..];
    (end >= 3).then_some(())
}

/// Take `[+-]hours[:minutes[:seconds]]` off the front, in seconds.
fn time(rest: &mut &str) -> Option<i64> {
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || "+-:".contains(c)))
        .unwrap_or(rest.len());
    let (text, after) = rest.split_at(end);
    *rest = after;
    let (sign, digits) = match text.strip_prefix('-') {
        Some(digits) => (-1, digits),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let mut seconds = 0;
    for (part, unit) in digits.splitn(3, ':').zip([3600, 60, 1]) {
        // Up to a week, which is what a rule may use.
        seconds += i64::from(part.parse::<u8>().ok()?) * unit;
    }
    Some(sign * seconds)
}

/// The seconds from 1970 to `day[/time]` of `year` on the zone's own clock: `Mmonth.week.weekday` (week 5 is the last), `Jday` from 1
/// without 29 February, or the day from 0 with it. Two o'clock when no time is given.
fn moment(text: &str, year: i64) -> Option<i64> {
    let (day, clock) = match text.split_once('/') {
        Some((day, mut clock)) => (day, time(&mut clock)?),
        None => (text, 2 * 3600),
    };
    let new_year = day_number(year, 1);
    let day = if let Some(date) = day.strip_prefix('M') {
        let mut parts = date.splitn(3, '.').map(|p| p.parse::<i64>().ok());
        let (month, week, weekday) = (parts.next()??, parts.next()??, parts.next()??);
        if !((1..=12).contains(&month) && (1..=5).contains(&week) && (0..=6).contains(&weekday)) {
            return None;
        }
        let first = day_number(year, month);
        // 1970-01-01 was a Thursday, day 4.
        let day = first + (weekday - (first + 4)).rem_euclid(7) + 7 * (week - 1);
        let next = if month == 12 {
            day_number(year + 1, 1)
        } else {
            day_number(year, month + 1)
        };
        if day < next { day } else { day - 7 }
    } else if let Some(day) = day.strip_prefix('J') {
        let day = i64::from(day.parse::<u16>().ok()?);
        let leap = day_number(year, 3) - new_year == 60;
        new_year + day - 1 + i64::from(leap && day >= 60)
    } else {
        new_year + i64::from(day.parse::<u16>().ok()?)
    };
    Some(day * DAY + clock)
}

/// The days from 1970-01-01 to the first of `month` (1 to 12) of `year`.
fn day_number(year: i64, month: i64) -> i64 {
    // Counted in years that begin in March, so that the leap day is the last.
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let leaps = year.div_euclid(4) - year.div_euclid(100) + year.div_euclid(400);
    year * 365 + leaps + (153 * month + 2) / 5 - 719_468
}

/// The year the day `day` after 1970-01-01 is in.
fn year_of(day: i64) -> i64 {
    let mut year = 1970 + day.div_euclid(366);
    while day_number(year + 1, 1) <= day {
        year += 1;
    }
    year
}

#[cfg(test)]
#[path = "zone_file_tests.rs"]
mod tests;
