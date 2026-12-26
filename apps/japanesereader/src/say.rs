//! Numbers, dates and names as a person writes them.

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub fn thousands(number: usize) -> String {
    if number < 1_000 {
        return number.to_string();
    }
    format!("{},{:03}", number / 1_000, number % 1_000)
}

/// A first letter in capitals, for the title of a page or of a section.
pub fn sentence(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// The date on the first line of a data file, written out. One that is not a
/// date is shown as it stands.
pub fn date_of(file: &str) -> String {
    let stamp = file.lines().next().unwrap_or_default();
    date(stamp).unwrap_or_else(|| stamp.to_owned())
}

fn date(stamp: &str) -> Option<String> {
    let mut parts = stamp.split('-');
    let year = parts.next()?;
    let month: usize = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    let name = MONTHS.get(month.checked_sub(1)?)?;
    Some(format!("{day} {name} {year}"))
}

/// How often something is met.
pub fn times(count: usize) -> String {
    match count {
        1 => "once".to_owned(),
        2 => "twice".to_owned(),
        count => format!("{} times", thousands(count)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_names_are_written_plainly() {
        assert_eq!(thousands(12), "12");
        assert_eq!(thousands(1_000), "1,000");
        assert_eq!(thousands(15_867), "15,867");
        assert_eq!(sentence("word; speech"), "Word; speech");
        assert_eq!(times(1), "once");
        assert_eq!(times(2), "twice");
        assert_eq!(times(14), "14 times");
    }

    #[test]
    fn the_date_of_a_file_is_written_out() {
        assert_eq!(date_of("2026-12-05\nrest"), "5 December 2026");
        assert_eq!(date_of("2026-13-05"), "2026-13-05");
        assert_eq!(date_of(""), "");
    }
}
