//! Names for the files a session writes.
//!
//! Local time is what a DJ reads, but the standard library carries no calendar. This module turns
//! the seconds a clock reports into a civil date, the way a wall clock would: the arithmetic is the
//! one every date library uses, and the tests pin it to dates that are easy to check by hand.
#![cfg_attr(not(test), deny(clippy::unwrap_used))]

/// Days from 1970-01-01 to the civil date that `days` days later.
#[must_use]
pub fn civil_from_days(days: i64) -> (i32, u32, u32) {
    // Howard Hinnant's `civil_from_days`, shifted so the era starts in March: February is the month
    // that makes leap years awkward, and putting it at the end of the year removes the awkwardness.
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_position = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_position + 2) / 5 + 1;
    let month = if month_position < 10 {
        month_position + 3
    } else {
        month_position - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    (year as i32, month as u32, day as u32)
}

/// The name a recording written at `seconds` since the epoch wears: `rec-20261130-215500`, in UTC.
///
/// The standard library has no local-time call. A name an hour off is visible and harmless; a name
/// that pretends to be local and is not would be worse, so the file is named in UTC and the settings
/// window says which folder it went to.
#[must_use]
pub fn file_stem(seconds: i64) -> String {
    let local = seconds;
    let days = local.div_euclid(86_400);
    let rest = local.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let hour = rest / 3_600;
    let minute = (rest % 3_600) / 60;
    let second = rest % 60;
    format!("rec-{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}
