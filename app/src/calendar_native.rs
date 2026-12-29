//! Local wall-clock navigation and the rewind search grammar. Keep offsets
//! in UTF-16 code units so literal terms, paths and mixed text stay intact.
use std::{
    ffi::c_void,
    ptr, slice,
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(windows)]
use lifeos_win::protection::{local_instant, local_parts};
#[cfg(windows)]
fn day_boundary(ms: i64, offset: i32) -> Option<i64> {
    use crate::platform::{Calendar, Local};
    Local::day(ms, offset).ok()
}

// Linux tests use a UTC calendar, just like platform::Local's test clock.
// Windows tests use the production local time and DST implementation.
#[cfg(all(test, not(windows)))]
mod utc {
    use super::month_length;
    const DAY: i64 = 86_400_000;
    fn year_days(y: i32) -> i64 {
        337 + month_length(y, 2) as i64
    }
    pub(super) fn local_parts(ms: i64) -> Option<[i32; 7]> {
        let days = ms / DAY;
        let mut remaining = days;
        let mut y = 1970;
        while remaining >= year_days(y) {
            remaining -= year_days(y);
            y += 1;
        }
        let mut m = 1;
        while remaining >= month_length(y, m) as i64 {
            remaining -= month_length(y, m) as i64;
            m += 1;
        }
        let sec = ((ms % DAY) / 1000) as i32;
        Some([
            y,
            m,
            remaining as i32 + 1,
            sec / 3600,
            sec / 60 % 60,
            sec % 60,
            ((days + 4) % 7) as i32,
        ])
    }
    pub(super) fn local_instant([y, m, d, hh, mm, ss]: [i32; 6]) -> Option<i64> {
        let days = (1970..y).map(year_days).sum::<i64>()
            + (1..m).map(|n| month_length(y, n) as i64).sum::<i64>()
            + d as i64
            - 1;
        Some(days * DAY + (hh * 3600 + mm * 60 + ss) as i64 * 1000)
    }
    pub(super) fn day_boundary(ms: i64, offset: i32) -> Option<i64> {
        Some((ms / DAY + offset as i64) * DAY)
    }
}
#[cfg(all(test, not(windows)))]
use utc::{day_boundary, local_instant, local_parts};

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
    pub weekday: i32,
}

#[no_mangle]
pub extern "C" fn ui_clock(ms: i64) -> Clock {
    let ms = ms.max(0);
    let [year, month, day, hour, minute, second, weekday] = (ms / 1000 <= 32_503_680_000)
        .then(|| local_parts(ms))
        .flatten()
        .unwrap_or([1900, 1, 0, 0, 0, 0, 0]);
    Clock {
        year,
        month,
        day,
        hour,
        minute,
        second,
        weekday,
    }
}

#[no_mangle]
pub unsafe extern "C" fn ui_time_label(ms: i64, style: i32, out: *mut u8, capacity: usize) {
    if out.is_null() || capacity == 0 {
        return;
    }
    let Clock {
        year,
        month,
        day,
        hour,
        minute,
        second,
        ..
    } = ui_clock(ms);
    let label = match style {
        0 => format!("{year:04}-{month:02}-{day:02}"),
        1 => format!("{hour:02}:{minute:02}"),
        _ => format!("{hour:02}:{minute:02}:{second:02}"),
    };
    let n = label.len().min(capacity - 1);
    ptr::copy_nonoverlapping(label.as_ptr(), out, n);
    *out.add(n) = 0;
}

#[export_name = "monthLength"]
pub extern "C" fn month_length(year: i32, month: i32) -> i32 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

#[export_name = "asLocal"]
pub extern "C" fn as_local(y: i32, m: i32, d: i32, hh: i32, mm: i32, ss: i32) -> i64 {
    if !(1970..=2999).contains(&y)
        || !(1..=12).contains(&m)
        || !(1..=month_length(y, m)).contains(&d)
        || !(0..=23).contains(&hh)
        || !(0..=59).contains(&mm)
        || !(0..=59).contains(&ss)
    {
        return -1;
    }
    local_instant([y, m, d, hh, mm, ss]).unwrap_or(-1)
}

#[no_mangle]
pub extern "C" fn ui_month_allowed(
    year: i32,
    month: i32,
    step: i32,
    first: i64,
    last: i64,
) -> bool {
    let edge = ui_clock(if step < 0 { first } else { last });
    let bound = edge.year * 12 + edge.month - 1;
    let next = year as i64 * 12 + month as i64 - 1 + step as i64;
    if step < 0 {
        next >= bound as i64
    } else {
        next <= bound as i64
    }
}

#[no_mangle]
pub unsafe extern "C" fn ui_change_month(
    year: &mut i32,
    month: &mut i32,
    day: &mut i32,
    step: i32,
    first: i64,
    last: i64,
) {
    if !ui_month_allowed(*year, *month, step, first, last) {
        return;
    }
    let target = *year as i64 * 12 + *month as i64 - 1 + step as i64;
    if !(1970 * 12..3000 * 12).contains(&target) {
        return;
    }
    *year = (target / 12) as i32;
    *month = (target % 12) as i32 + 1;
    *day = (*day).min(month_length(*year, *month));
}

#[no_mangle]
pub unsafe extern "C" fn ui_adjust_time(
    entered: &mut [i32; 3],
    field: i32,
    digits: &mut i32,
    delta: i32,
) {
    if let Some(value) = entered.get_mut(field as usize) {
        let count = if field == 0 { 24 } else { 60 };
        *value = (*value as i64 + delta as i64).rem_euclid(count) as i32;
        *digits = 0;
    }
}

#[no_mangle]
pub unsafe extern "C" fn ui_time_digit(
    entered: &mut [i32; 3],
    field: &mut i32,
    digits: &mut i32,
    digit: i32,
) -> bool {
    let Some(value) = entered.get_mut(*field as usize) else {
        return false;
    };
    if !(0..=9).contains(&digit) {
        return false;
    }
    let next = if *digits != 0 {
        *value * 10 + digit
    } else {
        digit
    };
    *value = next.min(if *field == 0 { 23 } else { 59 });
    if *digits == 1 {
        *field = (*field + 1).min(2);
        *digits = 0;
    } else {
        *digits = 1;
    }
    true
}

#[repr(C)]
pub struct Window {
    pub first: i64,
    pub last: i64,
    pub start: i64,
    pub end: i64,
    pub earlier: bool,
    pub later: bool,
    pub count: [usize; 2],
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Interval {
    pub start: i64,
    pub end: i64,
}

#[repr(i32)]
#[derive(Debug, PartialEq)]
pub enum DayState {
    Empty,
    Unknown,
    Recorded,
}

pub fn day_state(
    window: &Window,
    a: i64,
    b: i64,
    mut read: impl FnMut(usize, usize) -> Interval,
) -> DayState {
    use DayState::*;
    if a < 0 || b <= a || b <= window.first || a > window.last {
        return Empty;
    }
    for (lane, &count) in window.count.iter().enumerate() {
        let (mut low, mut high) = (0, count);
        while low < high {
            let mid = low + (high - low) / 2;
            if read(lane, mid).end <= a {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        if low < count && read(lane, low).start < b {
            return Recorded;
        }
    }
    // An unloaded day can be navigated to, but it is not known to contain a frame.
    if (window.earlier && a < window.start) || (window.later && b > window.end) {
        Unknown
    } else {
        Empty
    }
}

#[no_mangle]
pub unsafe extern "C" fn ui_day_state(
    window: &Window,
    a: i64,
    b: i64,
    model: *const c_void,
    read: unsafe extern "C" fn(*const c_void, usize, usize) -> Interval,
) -> DayState {
    day_state(window, a, b, |lane, index| read(model, lane, index))
}

impl Interval {
    fn checked(start: i64, end: i64) -> Option<Self> {
        (start >= 0 && end > start).then_some(Self { start, end })
    }
    fn day(year: i32, month: i32, day: i32) -> Option<Self> {
        let start = as_local(year, month, day, 0, 0, 0);
        if start < 0 {
            return None;
        }
        let (y, m, d) = if day < month_length(year, month) {
            (year, month, day + 1)
        } else if month < 12 {
            (year, month + 1, 1)
        } else {
            (year + 1, 1, 1)
        };
        // Construct the next civil midnight. Local days can be 23 or 25 hours.
        Self::checked(start, as_local(y, m, d, 0, 0, 0))
    }
}

fn number(s: &mut &str, max: usize) -> Option<i32> {
    let digits = s.bytes().take(max).take_while(u8::is_ascii_digit).count();
    let value = s[..digits].parse().ok()?;
    *s = &s[digits..];
    Some(value)
}

fn separator<'a>(s: &mut &'a str) -> Option<()> {
    *s = s.strip_prefix(['-', '/'])?;
    Some(())
}

fn parse_date(mut s: &str, cursor: i64, now: i64) -> Option<Interval> {
    let dated = if s.starts_with("今天") || s.starts_with("昨天") {
        let day = ui_clock(day_boundary(
            now,
            if s.starts_with("昨天") { -1 } else { 0 },
        )?);
        s = &s["今天".len()..];
        Some((day.year, day.month, day.day))
    } else if s.len() >= 8 && matches!(s.as_bytes().get(4), Some(b'-' | b'/')) {
        let year = number(&mut s, 4)?;
        separator(&mut s)?;
        let month = number(&mut s, 2)?;
        separator(&mut s)?;
        Some((year, month, number(&mut s, 2)?))
    } else {
        None
    };
    let (year, month, day) = if let Some((y, m, d)) = dated {
        if s.is_empty() {
            return Interval::day(y, m, d);
        }
        s = s.strip_prefix(' ')?;
        (y, m, d)
    } else {
        let date = ui_clock(cursor);
        (date.year, date.month, date.day)
    };
    let hour = number(&mut s, 2)?;
    s = s.strip_prefix(':')?;
    let minute = number(&mut s, 2)?;
    let (second, length) = if let Some(mut remainder) = s.strip_prefix(':') {
        let second = number(&mut remainder, 2)?;
        if !remainder.is_empty() {
            return None;
        }
        (second, 1000)
    } else if s.is_empty() {
        (0, 60000)
    } else {
        return None;
    };
    let start = as_local(year, month, day, hour, minute, second);
    Interval::checked(start, start + length)
}

fn inferred(prefix: &str, cursor: i64, now: i64) -> Option<Interval> {
    if matches!(prefix, "最近 15 分钟" | "最近15分钟") {
        let end = now.checked_add(1000)?;
        return Some(Interval {
            start: end - 900_000,
            end,
        });
    }
    let (date, hour) = if let Some(day) = prefix.strip_suffix("上午") {
        (day, 6)
    } else if let Some(day) = prefix.strip_suffix("下午") {
        (day, 12)
    } else {
        return parse_date(prefix, cursor, now);
    };
    let span = parse_date(if date.is_empty() { "今天" } else { date }, cursor, now)?;
    if span.end - span.start < 20 * 3_600_000 {
        return None;
    }
    let Clock {
        year, month, day, ..
    } = ui_clock(span.start);
    Interval::checked(
        as_local(year, month, day, hour, 0, 0),
        as_local(year, month, day, hour + 6, 0, 0),
    )
}

#[derive(Default, Debug)]
#[repr(C)]
pub struct Selection {
    pub from: i64,
    pub until: i64,
    pub label_start: usize,
    pub label_len: usize,
    pub term_start: usize,
    pub term_len: usize,
}

pub fn search(query: &[u16], cursor: i64, period: i32, mut literal: bool, now: i64) -> Selection {
    let whitespace = |ch: &u16| matches!(ch, 9 | 10 | 13 | 32);
    let mut start = query.iter().take_while(|ch| whitespace(ch)).count();
    let mut end = query
        .iter()
        .rposition(|ch| !whitespace(ch))
        .map_or(start, |i| i + 1);
    if end - start >= 2 && query[start] == 34 && query[end - 1] == 34 {
        start += 1;
        end -= 1;
        literal = true;
    }
    let mut out = Selection {
        term_start: start,
        term_len: end - start,
        ..Default::default()
    };
    let range = match period {
        1 => parse_date("今天", cursor, now),
        2 => parse_date("昨天", cursor, now),
        3 => Some(Interval {
            start: cursor.saturating_sub(900_000).max(0),
            end: cursor.saturating_add(900_001),
        }),
        4 => {
            let clock = ui_clock(cursor);
            Interval::day(clock.year, clock.month, clock.day)
        }
        5 => day_boundary(now, -6)
            .zip(parse_date("今天", cursor, now))
            .and_then(|(a, today)| Interval::checked(a, today.end)),
        _ if literal => None,
        _ => {
            // Longest complete prefix only. Never consume unrecognized text.
            let term = &query[start..end];
            (1..=term.len().min(24)).rev().find_map(|n| {
                if n < term.len() && !matches!(term[n], 9 | 32) {
                    return None;
                }
                let prefix = String::from_utf16(&term[..n]).ok()?;
                let interval = inferred(&prefix, cursor, now)?;
                out.label_start = start;
                out.label_len = n;
                let skip = term[n..]
                    .iter()
                    .take_while(|&&c| matches!(c, 9 | 32))
                    .count();
                out.term_start = start + n + skip;
                out.term_len = end - out.term_start;
                Some(interval)
            })
        }
    };
    if let Some(span) = range {
        out.from = span.start;
        out.until = span.end;
    }
    out
}

#[no_mangle]
pub unsafe extern "C" fn ui_search_time(
    query: *const u16,
    len: usize,
    cursor: i64,
    period: i32,
    literal: bool,
    out: &mut Selection,
) -> bool {
    if query.is_null() && len != 0 {
        return false;
    }
    let query = if len == 0 {
        &[]
    } else {
        slice::from_raw_parts(query, len)
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
        * 1000;
    *out = search(query, cursor, period, literal, now);
    out.until > out.from
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i32, m: i32, d: i32, h: i32, min: i32, s: i32) -> i64 {
        let t = as_local(y, m, d, h, min, s);
        assert!(t >= 0);
        t
    }
    fn query(text: &str, period: i32, literal: bool) -> (String, String, i64, i64) {
        let wide = text.encode_utf16().collect::<Vec<_>>();
        let cursor = at(2024, 2, 29, 15, 0, 0);
        let now = at(2025, 1, 1, 10, 12, 42);
        let selection = search(&wide, cursor, period, literal, now);
        let part =
            |start: usize, len: usize| String::from_utf16(&wide[start..start + len]).unwrap();
        (
            part(selection.label_start, selection.label_len),
            part(selection.term_start, selection.term_len),
            selection.from,
            selection.until,
        )
    }

    #[test]
    fn civil_dates_reject_overflow_and_validate_leap_centuries() {
        assert_eq!(month_length(2000, 2), 29);
        assert_eq!(month_length(2100, 2), 28);
        assert_eq!(month_length(2400, 2), 29);
        for [y, m, d, hh, mm, ss] in [
            [1969, 12, 31, 23, 59, 59],
            [3000, 1, 1, 0, 0, 0],
            [2023, 2, 29, 0, 0, 0],
            [2024, 4, 31, 12, 0, 0],
            [2024, 13, 1, 0, 0, 0],
            [2024, 2, 29, 24, 0, 0],
            [2024, 2, 29, 0, 60, 0],
            [2024, 2, 29, 0, 0, 60],
        ] {
            assert_eq!(as_local(y, m, d, hh, mm, ss), -1);
        }
        let t = at(2024, 2, 29, 15, 2, 3);
        assert_eq!(ui_clock(t + 999).weekday, 4);
        let mut out = [0; 32];
        for (style, expected) in [(0, "2024-02-29"), (1, "15:02"), (2, "15:02:03")] {
            unsafe {
                ui_time_label(t, style, out.as_mut_ptr(), out.len());
            }
            assert_eq!(
                std::ffi::CStr::from_bytes_until_nul(&out)
                    .unwrap()
                    .to_str()
                    .unwrap(),
                expected
            );
        }
    }

    #[test]
    fn exact_separated_prefixes_preserve_mixed_language_terms() {
        let expected = (
            "昨天下午".into(),
            "验收报告 🗂️ PDF".into(),
            at(2024, 12, 31, 12, 0, 0),
            at(2024, 12, 31, 18, 0, 0),
        );
        assert_eq!(
            query("\t 昨天下午 \t验收报告 🗂️ PDF\r\n", 0, false),
            expected
        );
        let minute = at(2024, 2, 29, 9, 3, 0);
        assert_eq!(
            query("9:3\tabc", 0, false),
            ("9:3".into(), "abc".into(), minute, minute + 60_000)
        );
        let second = at(2025, 1, 1, 9, 3, 7);
        assert_eq!(
            query("今天 9:03:07 PR #4", 0, false),
            ("今天 9:03:07".into(), "PR #4".into(), second, second + 1000)
        );
        assert_eq!(
            query("2024/2-29 上午", 0, false),
            (
                "2024/2-29".into(),
                "上午".into(),
                at(2024, 2, 29, 0, 0, 0),
                at(2024, 3, 1, 0, 0, 0)
            )
        );
        assert_eq!(
            query("2024/02/29上午 Notes", 0, false),
            (
                "2024/02/29上午".into(),
                "Notes".into(),
                at(2024, 2, 29, 6, 0, 0),
                at(2024, 2, 29, 12, 0, 0)
            )
        );
        assert_eq!(
            query("下午", 0, false),
            (
                "下午".into(),
                String::new(),
                at(2025, 1, 1, 12, 0, 0),
                at(2025, 1, 1, 18, 0, 0)
            )
        );
    }

    #[test]
    fn opaque_or_invalid_tokens_pass_through_without_rewriting() {
        for input in [
            r"C:\2024-02-29\发票.png",
            "2024/02/29/file",
            "2024-02-30 invalid",
            "24:00 invalid",
            "今天计划",
            "1234567890",
            "git log --since=yesterday",
            "09:31:25Z",
            "昨天\n报告",
            "2024-02-29T10:30",
            "09:99",
            "2:3:4:5",
            "🧭 最近15分钟",
            "",
        ] {
            assert_eq!(
                query(input, 0, false),
                (String::new(), input.to_owned(), 0, 0),
                "{input}"
            );
        }
        assert_eq!(
            query("\"今天 meeting\"", 0, false),
            ("".into(), "今天 meeting".into(), 0, 0)
        );
        assert_eq!(
            query("昨天文档", 0, true),
            ("".into(), "昨天文档".into(), 0, 0)
        );
        assert_eq!(
            query("昨天下午 报告", 0, true),
            ("".into(), "昨天下午 报告".into(), 0, 0)
        );
        let broken = [0xD800u16, 32, 0xDC00];
        let result = search(&broken, 0, 0, false, 0);
        assert_eq!(
            (result.term_start, result.term_len, result.label_len),
            (0, 3, 0)
        );
    }

    #[test]
    fn explicit_ranges_override_inference_and_keep_the_term() {
        let cursor = at(2024, 2, 29, 15, 0, 0);
        let today = at(2025, 1, 1, 0, 0, 0);
        let tomorrow = at(2025, 1, 2, 0, 0, 0);
        for (period, from, until) in [
            (1, today, tomorrow),
            (2, at(2024, 12, 31, 0, 0, 0), today),
            (3, cursor - 900_000, cursor + 900_001),
            (4, at(2024, 2, 29, 0, 0, 0), at(2024, 3, 1, 0, 0, 0)),
            (5, at(2024, 12, 26, 0, 0, 0), tomorrow),
        ] {
            assert_eq!(
                query("\"昨天下午 test\"", period, false),
                ("".into(), "昨天下午 test".into(), from, until)
            );
        }
        for prefix in ["最近 15 分钟", "最近15分钟"] {
            let end = at(2025, 1, 1, 10, 12, 43);
            assert_eq!(
                query(&format!("{prefix} 文档"), 0, false),
                (prefix.into(), "文档".into(), end - 900_000, end)
            );
        }
        let clamped = search(&[], 222, 3, true, 0);
        assert_eq!((clamped.from, clamped.until), (0, 900_223));
    }

    #[test]
    fn stepping_months_and_typing_time_fields_stays_in_bounds() {
        let (first, last) = (at(2024, 2, 1, 0, 0, 0), at(2024, 3, 31, 23, 59, 59));
        let (mut y, mut m, mut d) = (2024, 3, 31);
        unsafe {
            ui_change_month(&mut y, &mut m, &mut d, -1, first, last);
            assert_eq!((y, m, d), (2024, 2, 29));
            ui_change_month(&mut y, &mut m, &mut d, -1, first, last);
            assert_eq!((y, m, d), (2024, 2, 29));
            let (mut time, mut field, mut digits) = ([0, 0, 0], 0, 0);
            for digit in [2, 9, 6, 7, 0, 1] {
                assert!(ui_time_digit(&mut time, &mut field, &mut digits, digit));
            }
            assert_eq!((time, field, digits), ([23, 59, 1], 2, 0));
            ui_adjust_time(&mut time, 0, &mut digits, 1);
            ui_adjust_time(&mut time, 1, &mut digits, 1);
            ui_adjust_time(&mut time, 2, &mut digits, -2);
            assert_eq!(time, [0, 0, 59]);
        }
    }

    #[test]
    fn unloaded_days_remain_navigable_and_only_overlapping_runs_count() {
        use DayState::*;
        let window = Window {
            first: 100,
            last: 900,
            start: 200,
            end: 800,
            earlier: true,
            later: true,
            count: [1, 2],
        };
        let days = [vec![(300, 400)], vec![(215, 225), (600, 650)]];
        let state = |a, b| {
            day_state(&window, a, b, |lane, i| {
                let (start, end) = days[lane][i];
                Interval { start, end }
            })
        };
        assert_eq!(state(0, 100), Empty);
        assert_eq!(state(100, 200), Unknown);
        assert_eq!(state(200, 215), Empty);
        assert_eq!(state(210, 216), Recorded);
        assert_eq!(state(299, 400), Recorded);
        assert_eq!(state(400, 600), Empty);
        assert_eq!(state(610, 801), Recorded);
        assert_eq!(state(800, 901), Unknown);
        assert_eq!(state(901, 950), Empty);
    }
}
