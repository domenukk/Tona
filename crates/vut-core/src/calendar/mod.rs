//! Pure `#![no_std]` Gregorian civil calendar and clock arithmetic for `DatePicker` and `TimePicker`.
//!
//! Zero external date/time crate dependencies — works identically on bare-metal embedded,
//! WebAssembly, mobile, and desktop targets.

use alloc::{format, string::String, vec::Vec};

use serde::{Deserialize, Serialize};

/// Number of days in one calendar week.
pub const DAYS_PER_WEEK: usize = 7;
/// Number of rows rendered in a standard fixed-height month calendar grid.
pub const CALENDAR_GRID_ROWS: usize = 6;
/// Total cells (`42`) in a fixed 6×7 month grid.
pub const CALENDAR_GRID_CELLS: usize = DAYS_PER_WEEK * CALENDAR_GRID_ROWS;

/// Gregorian civil calendar date (`YYYY-MM-DD`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct CivilDate {
    /// Four-digit signed year (e.g. `2026`).
    pub year: i32,
    /// Month in `1..=12`.
    pub month: u8,
    /// Day of month in `1..=31`.
    pub day: u8,
}

impl Default for CivilDate {
    fn default() -> Self {
        Self {
            year: 2026,
            month: 1,
            day: 1,
        }
    }
}

impl CivilDate {
    /// Constructs a valid clamped Gregorian date.
    #[must_use]
    pub fn new(year: i32, month: u8, day: u8) -> Self {
        let clamped_month = month.clamp(1, 12);
        let max_day = days_in_month(year, clamped_month);
        Self {
            year,
            month: clamped_month,
            day: day.clamp(1, max_day),
        }
    }

    /// Clamps this date inclusively between optional `min` and `max` bounds.
    #[must_use]
    pub fn clamped(self, min: Option<Self>, max: Option<Self>) -> Self {
        let mut out = Self::new(self.year, self.month, self.day);
        if let Some(lo) = min
            && out < lo
        {
            out = lo;
        }
        if let Some(hi) = max
            && out > hi
        {
            out = hi;
        }
        out
    }

    /// Shifts this date by `delta_months`, clamping the day to the target month's length.
    #[must_use]
    pub fn add_months(self, delta_months: i32) -> Self {
        let total = i64::from(self.year) * 12
            + i64::from(self.month.clamp(1, 12) - 1)
            + i64::from(delta_months);
        let next_year_i64 = total.div_euclid(12);
        if next_year_i64 > i64::from(i32::MAX) {
            return Self::new(i32::MAX, 12, self.day);
        }
        if next_year_i64 < i64::from(i32::MIN) {
            return Self::new(i32::MIN, 1, self.day);
        }
        let next_month = (total.rem_euclid(12) + 1) as u8;
        Self::new(next_year_i64 as i32, next_month, self.day)
    }

    /// Returns day-of-week (`0 = Sunday ..= 6 = Saturday`) via Tomohiko Sakamoto's algorithm.
    #[must_use]
    pub fn weekday_sunday_zero(self) -> u8 {
        const MONTH_OFFSETS: [i64; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
        let mut y = i64::from(self.year);
        let m = usize::from(self.month.clamp(1, 12));
        if m < 3 {
            y -= 1;
        }
        let offset = MONTH_OFFSETS.get(m.saturating_sub(1)).map_or(0, |&v| v);
        let w = (y + y.div_euclid(4) - y.div_euclid(100)
            + y.div_euclid(400)
            + offset
            + i64::from(self.day))
        .rem_euclid(7);
        w.to_le_bytes()[0]
    }

    /// Formats as ISO-8601 `YYYY-MM-DD`.
    #[must_use]
    pub fn format_iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// English full month name (`"January"` .. `"December"`).
    #[must_use]
    pub const fn month_name(self) -> &'static str {
        month_name(self.month)
    }
}

/// Returns `true` when `year` is a Gregorian leap year.
#[must_use]
pub const fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

/// Number of days in `(year, month)` where `month` is `1..=12`.
#[must_use]
pub const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// English full month label for `month` in `1..=12`.
#[must_use]
pub const fn month_name(month: u8) -> &'static str {
    match month {
        1 => "January",
        2 => "February",
        3 => "March",
        4 => "April",
        5 => "May",
        6 => "June",
        7 => "July",
        8 => "August",
        9 => "September",
        10 => "October",
        11 => "November",
        12 => "December",
        _ => "Unknown",
    }
}

/// Short weekday column headers starting on Sunday.
pub const WEEKDAY_SHORT_NAMES: [&str; DAYS_PER_WEEK] = ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"];

/// Single cell inside a 6×7 calendar month grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarCell {
    /// Full civil date represented by this cell.
    pub date: CivilDate,
    /// `true` when this date belongs to the currently viewed month.
    pub in_current_month: bool,
}

/// Builds a deterministic 42-cell (6×7) Sunday-first calendar grid for `(year, month)`.
#[must_use]
pub fn build_month_grid(year: i32, month: u8) -> Vec<CalendarCell> {
    let clamped_month = month.clamp(1, 12);
    let first = CivilDate::new(year, clamped_month, 1);
    let leading = usize::from(first.weekday_sunday_zero());
    let curr_days = usize::from(days_in_month(year, clamped_month));

    let prev = first.add_months(-1);
    let prev_days = usize::from(days_in_month(prev.year, prev.month));
    let next = first.add_months(1);

    let mut cells = Vec::with_capacity(CALENDAR_GRID_CELLS);
    for idx in 0..CALENDAR_GRID_CELLS {
        if idx < leading {
            let day_val = prev_days.saturating_sub(leading.saturating_sub(1).saturating_sub(idx));
            let day = (day_val as u8).max(1);
            cells.push(CalendarCell {
                date: CivilDate::new(prev.year, prev.month, day),
                in_current_month: false,
            });
        } else if idx < leading + curr_days {
            let day = (idx - leading + 1) as u8;
            cells.push(CalendarCell {
                date: CivilDate::new(year, clamped_month, day),
                in_current_month: true,
            });
        } else {
            let day = (idx - leading - curr_days + 1) as u8;
            cells.push(CalendarCell {
                date: CivilDate::new(next.year, next.month, day),
                in_current_month: false,
            });
        }
    }
    cells
}

/// Display clock format for [`CivilTime`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ClockFormat {
    /// 24-hour clock (`00:00` .. `23:59`).
    #[default]
    Hour24,
    /// 12-hour clock (`12:00 AM` .. `11:59 PM`).
    Hour12,
}

/// Wall-clock time (`hour: 0..=23`, `minute: 0..=59`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
pub struct CivilTime {
    /// Hour in `0..=23`.
    pub hour: u8,
    /// Minute in `0..=59`.
    pub minute: u8,
}

impl CivilTime {
    /// Creates a clamped wall-clock time.
    #[must_use]
    pub const fn new(hour: u8, minute: u8) -> Self {
        Self {
            hour: if hour > 23 { 23 } else { hour },
            minute: if minute > 59 { 59 } else { minute },
        }
    }

    /// Steps hours with 24-hour wrap-around.
    #[must_use]
    pub fn step_hour(self, delta: i32) -> Self {
        let next = (i64::from(self.hour) + i64::from(delta)).rem_euclid(24);
        Self::new(next.to_le_bytes()[0], self.minute)
    }

    /// Steps minutes with 60-minute wrap-around (carrying into hours when wrapping).
    #[must_use]
    pub fn step_minute(self, delta: i32) -> Self {
        let total = (i64::from(self.hour) * 60 + i64::from(self.minute) + i64::from(delta))
            .rem_euclid(24 * 60);
        let h = total.div_euclid(60).to_le_bytes()[0];
        let m = total.rem_euclid(60).to_le_bytes()[0];
        Self::new(h, m)
    }

    /// Toggles AM/PM by shifting 12 hours modulo 24.
    #[must_use]
    pub const fn toggle_meridiem(self) -> Self {
        Self::new((self.hour % 24 + 12) % 24, self.minute)
    }

    /// Returns `true` when `hour >= 12` (PM).
    #[must_use]
    pub const fn is_pm(self) -> bool {
        self.hour >= 12
    }

    /// Formats the time according to `format`.
    #[must_use]
    pub fn format_display(self, format: ClockFormat) -> String {
        match format {
            ClockFormat::Hour24 => format!("{:02}:{:02}", self.hour, self.minute),
            ClockFormat::Hour12 => {
                let h12 = match self.hour % 12 {
                    0 => 12,
                    h => h,
                };
                let suffix = if self.is_pm() { "PM" } else { "AM" };
                format!("{h12:02}:{:02} {suffix}", self.minute)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leap_years_and_month_lengths_are_exact() {
        assert!(is_leap_year(2000));
        assert!(is_leap_year(2024));
        assert!(!is_leap_year(1900));
        assert!(!is_leap_year(2026));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(CivilDate::new(2026, 2, 31), CivilDate::new(2026, 2, 28));
    }

    #[test]
    fn sakamoto_weekday_and_month_grid_layout_match_gregorian() {
        // 2026-11-26 is Thursday (4)
        let d = CivilDate::new(2026, 11, 26);
        assert_eq!(d.weekday_sunday_zero(), 4);
        assert_eq!(d.format_iso(), "2026-11-26");

        let grid = build_month_grid(2026, 11);
        assert_eq!(grid.len(), CALENDAR_GRID_CELLS);
        // 2026-11-01 is Sunday (0)
        assert_eq!(
            grid.first().map(|c| c.date),
            Some(CivilDate::new(2026, 11, 1))
        );
        assert_eq!(grid.first().map(|c| c.in_current_month), Some(true));
        assert_eq!(
            grid.get(30).map(|c| c.date),
            Some(CivilDate::new(2026, 12, 1))
        );
        assert_eq!(grid.get(30).map(|c| c.in_current_month), Some(false));
    }

    #[test]
    fn civil_time_stepping_and_formatting_wrap_cleanly() {
        let t = CivilTime::new(23, 55).step_minute(10);
        assert_eq!(t, CivilTime::new(0, 5));
        assert_eq!(t.format_display(ClockFormat::Hour24), "00:05");
        assert_eq!(t.format_display(ClockFormat::Hour12), "12:05 AM");
        let pm = t.toggle_meridiem();
        assert_eq!(pm.format_display(ClockFormat::Hour12), "12:05 PM");
    }

    #[test]
    fn extreme_year_and_delta_bounds_never_overflow() {
        // Sakamoto weekday at signed 32-bit year extremes (including Jan/Feb y -= 1)
        let min_jan = CivilDate::new(i32::MIN, 1, 1);
        assert!(min_jan.weekday_sunday_zero() < 7);
        let min_mar = CivilDate::new(i32::MIN, 3, 1);
        assert!(min_mar.weekday_sunday_zero() < 7);
        let max_dec = CivilDate::new(i32::MAX, 12, 31);
        assert!(max_dec.weekday_sunday_zero() < 7);

        // Month stepping and grid construction at i32 extremes compute exact i64 years or saturate cleanly
        assert_eq!(max_dec.add_months(1), CivilDate::new(i32::MAX, 12, 31));
        assert_eq!(min_jan.add_months(-1), CivilDate::new(i32::MIN, 1, 1));
        assert_eq!(
            CivilDate::new(2026, 6, 15).add_months(i32::MAX),
            CivilDate::new(178_958_997, 1, 15)
        );
        assert_eq!(
            CivilDate::new(2026, 6, 15).add_months(i32::MIN),
            CivilDate::new(-178_954_945, 10, 15)
        );
        assert_eq!(
            CivilDate::new(2_000_000_000, 6, 15).add_months(i32::MAX),
            CivilDate::new(i32::MAX, 12, 15)
        );
        assert_eq!(
            CivilDate::new(-2_000_000_000, 6, 15).add_months(i32::MIN),
            CivilDate::new(i32::MIN, 1, 15)
        );
        assert_eq!(build_month_grid(i32::MIN, 1).len(), CALENDAR_GRID_CELLS);
        assert_eq!(build_month_grid(i32::MAX, 12).len(), CALENDAR_GRID_CELLS);

        // Exact modular clock stepping under i32::MAX / i32::MIN deltas (2^31 - 1 == 7 mod 24, 127 mod 1440)
        assert_eq!(
            CivilTime::new(1, 30).step_hour(i32::MAX),
            CivilTime::new(8, 30)
        );
        assert_eq!(
            CivilTime::new(1, 30).step_hour(i32::MIN),
            CivilTime::new(17, 30)
        );
        assert_eq!(
            CivilTime::new(1, 30).step_minute(i32::MAX),
            CivilTime::new(3, 37)
        );
        assert_eq!(
            CivilTime::new(1, 30).step_minute(i32::MIN),
            CivilTime::new(23, 22)
        );
        assert_eq!(
            (CivilTime {
                hour: 255,
                minute: 59
            })
            .toggle_meridiem(),
            CivilTime::new(3, 59)
        );
    }
}
