//! Names of files that come from somewhere else.

/// So many bytes a name may have. Most systems take 255, and a number and an
/// ending may still come to it.
const MOST: usize = 200;

/// A name that stays in the folder it is written to and looks like what it is.
pub fn safe(name: &str) -> String {
    let is_bad = |c: char| {
        c.is_control()
            || "/\\:".contains(c)
            // They turn the way around in which a name is read.
            || ('\u{202A}'..='\u{202E}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c)
    };
    let s: String = name
        .chars()
        .map(|c| if is_bad(c) { '_' } else { c })
        .collect();
    let mut s = s.trim().trim_start_matches('.').to_string();
    if s.len() > MOST {
        let end = s.rsplit_once('.').map_or("", |e| e.1);
        let end: String = end.chars().take(12).collect();
        let mut room = MOST - end.len() - 1;
        let fits = |c: &char| {
            let is_in = c.len_utf8() <= room;
            room = if is_in { room - c.len_utf8() } else { 0 };
            is_in
        };
        s = s.chars().take_while(fits).collect();
        if !end.is_empty() {
            s = format!("{s}.{end}");
        }
    }
    match s.is_empty() {
        true => "Download".into(),
        false => s,
    }
}

#[cfg(test)]
mod tests {
    use super::{safe, MOST};

    #[test]
    fn a_file_gets_a_name_that_stays_in_its_folder() {
        for (name, is) in [
            ("../../.zshrc", "_.._.zshrc"),
            ("..", "Download"),
            ("a\u{202E}gpj.exe", "a_gpj.exe"),
            ("", "Download"),
            ("C:\\a.txt", "C__a.txt"),
            (" letter.txt\n", "letter.txt_"),
        ] {
            assert_eq!(safe(name), is);
        }
        let long = safe(&("é".repeat(500) + ".pdf"));
        assert!(long.len() <= MOST && long.ends_with("é.pdf"));
        // Some letters take four bytes each, also in the ending.
        let long = safe(&("𝒶".repeat(99) + "." + &"𝒷".repeat(99)));
        assert!(
            long.len() <= MOST && long.len() > MOST - 4,
            "{}",
            long.len()
        );
    }
}
