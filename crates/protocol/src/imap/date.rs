//! IMAP date formatting (RFC 3501 section 6.4.5).
//!
//! Uses Howard Hinnant's civil date algorithm for days since 1970-01-01.

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Formats seconds since the Unix epoch as an IMAP `date-time` in UTC.
///
/// # Example
/// ```
/// use haku_protocol::imap::date::internal_date;
/// assert_eq!(internal_date(0), "01-Jan-1970 00:00:00 +0000");
/// ```
#[must_use]
pub fn internal_date(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let time = seconds.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let month_name = usize::try_from(month - 1)
        .ok()
        .and_then(|index| MONTHS.get(index))
        .copied()
        .unwrap_or("Jan");
    format!(
        "{day:02}-{month_name}-{year:04} {:02}:{:02}:{:02} +0000",
        time / 3600,
        time % 3600 / 60,
        time % 60
    )
}

#[cfg(test)]
mod tests {
    use super::internal_date;

    #[test]
    fn internal_date_is_utc() {
        assert_eq!(internal_date(0), "01-Jan-1970 00:00:00 +0000");
        assert_eq!(internal_date(1_764_892_800), "05-Dec-2025 00:00:00 +0000");
        assert_eq!(
            internal_date(951_782_400 + 3661),
            "29-Feb-2000 01:01:01 +0000"
        );
    }
}
