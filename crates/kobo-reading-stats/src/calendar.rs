//! Days, months and weekdays, counted from the first of January 1970 as the
//! rest of Cobalt counts them.

/// The first day of `year`, as days since 1970.
#[must_use]
pub fn new_year(year: u16) -> i64 {
    let before = i64::from(year) - 1;
    before * 365 + before / 4 - before / 100 + before / 400 - 719_162
}

/// How long each month of `year` is.
#[must_use]
pub fn months(year: u16) -> [u8; 12] {
    let february = if new_year(year + 1) - new_year(year) == 366 {
        29
    } else {
        28
    };
    [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

/// The day of the week, 0 for Monday.
#[must_use]
pub fn weekday(day: i64) -> usize {
    // The first of January 1970 was a Thursday.
    usize::try_from((day + 3).rem_euclid(7)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_calendar_agrees_with_days_that_are_known() {
        assert_eq!(new_year(1970), 0);
        assert_eq!(new_year(2026), 20_454);
        assert_eq!(weekday(new_year(2026)), 3, "a Thursday");
        assert_eq!(weekday(new_year(2024)), 0, "a Monday");
        assert_eq!(months(2024)[1], 29);
        assert_eq!(months(2100)[1], 28);
    }
}
