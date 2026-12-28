//! The applications the owner lets keep the reader awake.
//!
//! The runtime asks the question and writes the answer down here, and
//! Settings reads it back to show the owner what they agreed to and to let
//! them take it back. It is one small file in the folder Settings keeps its
//! own choices in, a line for each application: its identifier, a space, and
//! the name the owner knows it by. The name travels with it because Settings
//! has no other way to learn what `tailscale` calls itself on the launcher
//! without asking for the whole catalog.
use std::fmt::Write as _;

/// The key in Settings' own store, and the name of the file.
pub const KEY: &str = "awake-apps";

/// The most applications kept. There are fewer than this that ask, and a
/// file somebody lengthened by hand should not become a list with no end.
pub const MOST: usize = 64;

/// The longest name kept, in characters. A launcher tile holds fewer.
const LONGEST: usize = 40;

/// One application the owner said yes to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Agreed {
    pub id: String,
    pub name: String,
}

/// Reads the file. A line that is not an identifier and a name is left out
/// rather than spoiling the ones beside it.
#[must_use]
pub fn decode(data: &[u8]) -> Vec<Agreed> {
    let mut agreed: Vec<Agreed> = Vec::new();
    for line in String::from_utf8_lossy(data).lines() {
        let (id, name) = line.split_once(' ').unwrap_or((line, line));
        if agreed.len() == MOST {
            break;
        }
        if is_id(id) && !agreed.iter().any(|app| app.id == id) {
            agreed.push(Agreed {
                id: id.to_owned(),
                name: name.trim().to_owned(),
            });
        }
    }
    agreed
}

#[must_use]
pub fn encode(agreed: &[Agreed]) -> Vec<u8> {
    let mut text = String::new();
    for app in agreed.iter().take(MOST) {
        let name: String = app
            .name
            .chars()
            .map(|letter| if letter.is_control() { ' ' } else { letter })
            .take(LONGEST)
            .collect();
        let name = name.trim();
        let name = if name.is_empty() { &app.id } else { name };
        let _ = writeln!(text, "{} {name}", app.id);
    }
    text.into_bytes()
}

/// Whether `id` can be an application's identifier. A looser test than the
/// Store's: this only has to keep a stray line from being taken for one.
fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agreed(id: &str, name: &str) -> Agreed {
        Agreed {
            id: id.to_owned(),
            name: name.to_owned(),
        }
    }

    #[test]
    fn what_is_written_down_is_read_back() {
        let apps = [
            agreed("musicstand", "Music Stand"),
            agreed("calibre-web", "Library"),
        ];
        assert_eq!(
            encode(&apps),
            b"musicstand Music Stand\ncalibre-web Library\n"
        );
        assert_eq!(decode(&encode(&apps)), apps);
        assert_eq!(decode(b""), []);
    }

    #[test]
    fn a_line_that_is_no_application_is_left_out_and_the_rest_are_kept() {
        let read = decode(b"frame Frame\n\n../store Store\nFRAME Frame\nframe Twice\nbirds\n");
        assert_eq!(read, [agreed("frame", "Frame"), agreed("birds", "birds")]);
    }

    #[test]
    fn a_name_cannot_start_a_line_of_its_own() {
        let apps = [agreed("frame", "Fra\nbirds Birds"), agreed("morse", " ")];
        assert_eq!(
            decode(&encode(&apps)),
            [agreed("frame", "Fra birds Birds"), agreed("morse", "morse")]
        );
    }

    #[test]
    fn a_file_lengthened_by_hand_is_read_only_so_far() {
        let long = (0..200).fold(String::new(), |mut long, number| {
            let _ = writeln!(long, "app{number} App");
            long
        });
        assert_eq!(decode(long.as_bytes()).len(), MOST);
    }
}
