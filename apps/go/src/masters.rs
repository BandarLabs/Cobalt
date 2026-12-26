//! The old games that come with the app.
//!
//! What was played, by whom, when and with what result are facts, and every
//! game here was checked move by move against the rules. Six of them carry the
//! notes printed with them in a book of 1908, long out of copyright.

/// One game: its file's name, its players with Black first, its year where
/// that is known, and a few words more: the stones Black was given, or the name
/// the game goes by.
#[derive(Clone, Copy, Debug)]
pub struct Master {
    pub file: &'static str,
    pub players: &'static str,
    pub year: &'static str,
    pub note: &'static str,
    text: &'static str,
}

/// The oldest first.
pub const ALL: [Master; 26] = [
    Master {
        file: "dosaku-peichin-1682",
        players: "Peichin Hamahika and Dosaku",
        year: "1682",
        note: "Four stones",
        text: include_str!("../assets/games/dosaku-peichin-1682.sgf"),
    },
    Master {
        file: "dosaku-shunchi-1684",
        players: "Yasui Shunchi and Dosaku",
        year: "1684",
        note: "Two stones",
        text: include_str!("../assets/games/dosaku-shunchi-1684.sgf"),
    },
    Master {
        file: "dochi-senkaku-1706",
        players: "Dochi and Yasui Senkaku",
        year: "1706",
        note: "",
        text: include_str!("../assets/games/dochi-senkaku-1706.sgf"),
    },
    Master {
        file: "retsugen-senkaku-1792",
        players: "Retsugen and Yasui Senkaku",
        year: "1792",
        note: "",
        text: include_str!("../assets/games/retsugen-senkaku-1792.sgf"),
    },
    Master {
        file: "chitoku-genjo-1812",
        players: "Yasui Chitoku and Genjo",
        year: "1812",
        note: "",
        text: include_str!("../assets/games/chitoku-genjo-1812.sgf"),
    },
    Master {
        file: "rittetsu-jowa-1815",
        players: "Hattori Rittetsu and Jowa",
        year: "1815",
        note: "",
        text: include_str!("../assets/games/rittetsu-jowa-1815.sgf"),
    },
    Master {
        file: "jowa-chitoku-1820",
        players: "Jowa and Yasui Chitoku",
        year: "1820",
        note: "",
        text: include_str!("../assets/games/jowa-chitoku-1820.sgf"),
    },
    Master {
        file: "blood-vomiting-1835",
        players: "Akaboshi Intetsu and Jowa",
        year: "1835",
        note: "Blood-vomiting",
        text: include_str!("../assets/games/blood-vomiting-1835.sgf"),
    },
    Master {
        file: "shintetsu-inseki-1835",
        players: "Yasui Shintetsu and Gennan Inseki",
        year: "1835",
        note: "With notes",
        text: include_str!("../assets/games/shintetsu-inseki-1835.sgf"),
    },
    Master {
        file: "shuwa-gennan-1842",
        players: "Shuwa and Gennan Inseki",
        year: "1842",
        note: "",
        text: include_str!("../assets/games/shuwa-gennan-1842.sgf"),
    },
    Master {
        file: "shusaku-sanchi-1843",
        players: "Shusaku and Yasui Sanchi",
        year: "1843",
        note: "",
        text: include_str!("../assets/games/shusaku-sanchi-1843.sgf"),
    },
    Master {
        file: "sanchi-shuwa-1844",
        players: "Yasui Sanchi and Shuwa",
        year: "1844",
        note: "",
        text: include_str!("../assets/games/sanchi-shuwa-1844.sgf"),
    },
    Master {
        file: "shusaku-saichiro-1844",
        players: "Shusaku and Kishimoto Saichiro",
        year: "1844",
        note: "",
        text: include_str!("../assets/games/shusaku-saichiro-1844.sgf"),
    },
    Master {
        file: "ear-reddening-1846",
        players: "Shusaku and Gennan Inseki",
        year: "1846",
        note: "Ear-reddening",
        text: include_str!("../assets/ear-reddening-1846.sgf"),
    },
    Master {
        file: "shusaku-gennan-1846",
        players: "Shusaku and Gennan Inseki",
        year: "1846",
        note: "",
        text: include_str!("../assets/games/shusaku-gennan-1846.sgf"),
    },
    Master {
        file: "shusaku-shuwa-1846",
        players: "Shusaku and Shuwa",
        year: "1846",
        note: "",
        text: include_str!("../assets/games/shusaku-shuwa-1846.sgf"),
    },
    Master {
        file: "shusaku-saburosuke-1847",
        players: "Shusaku and Tsuruoka Saburosuke",
        year: "1847",
        note: "",
        text: include_str!("../assets/games/shusaku-saburosuke-1847.sgf"),
    },
    Master {
        file: "shusaku-sanchi-1847",
        players: "Shusaku and Yasui Sanchi",
        year: "1847",
        note: "",
        text: include_str!("../assets/games/shusaku-sanchi-1847.sgf"),
    },
    Master {
        file: "showa-shusaku-1851",
        players: "Ito Showa and Shusaku",
        year: "1851",
        note: "",
        text: include_str!("../assets/games/showa-shusaku-1851.sgf"),
    },
    Master {
        file: "shusaku-shuwa-1851",
        players: "Shusaku and Shuwa",
        year: "1851",
        note: "",
        text: include_str!("../assets/games/shusaku-shuwa-1851.sgf"),
    },
    Master {
        file: "yuzo-shusaku-1853",
        players: "Ota Yuzo and Shusaku",
        year: "1853",
        note: "",
        text: include_str!("../assets/games/yuzo-shusaku-1853.sgf"),
    },
    Master {
        file: "uchigaki-shuho",
        players: "Uchigaki Sutekichi and Murase Shuho",
        year: "",
        note: "With notes",
        text: include_str!("../assets/games/uchigaki-shuho.sgf"),
    },
    Master {
        file: "iwasa-tsutsuki-1906",
        players: "Tsutsuki Yoneko and Iwasa Kei",
        year: "1906",
        note: "With notes",
        text: include_str!("../assets/games/iwasa-tsutsuki-1906.sgf"),
    },
    Master {
        file: "beginner-1907",
        players: "A beginner and a Japanese player",
        year: "1907",
        note: "With notes",
        text: include_str!("../assets/games/beginner-1907.sgf"),
    },
    Master {
        file: "ito-karigane-1907",
        players: "Ito Kotaro and Karigane Junichi",
        year: "1907",
        note: "With notes",
        text: include_str!("../assets/games/ito-karigane-1907.sgf"),
    },
    Master {
        file: "nagano-hirose-1907",
        players: "Nagano Keijiro and Hirose Heijiro",
        year: "1907",
        note: "With notes",
        text: include_str!("../assets/games/nagano-hirose-1907.sgf"),
    },
];

#[must_use]
pub fn find(file: &str) -> Option<&'static Master> {
    ALL.iter().find(|master| master.file == file)
}

#[must_use]
pub fn text(file: &str) -> Option<&'static str> {
    find(file).map(|master| master.text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Board, Game, Move, Stone};
    use crate::sgf;

    #[test]
    fn every_move_of_every_old_game_is_one_the_rules_allow() {
        for master in &ALL {
            let mut records = sgf::read(master.text.as_bytes()).expect(master.file);
            assert_eq!(records.len(), 1, "{}", master.file);
            let record = records.remove(0);
            let mut board = Board::new(record.lines);
            for &(point, stone) in &record.nodes[0].setup {
                board.set(point, stone);
            }
            let handicap = record.nodes[0].setup.len();
            let first = if handicap == 0 {
                Stone::Black
            } else {
                Stone::White
            };
            let mut game = Game::from_position(board, first);
            for node in &record.nodes {
                if let Some((stone, choice)) = node.play {
                    // A few records leave out the passes at the end, where
                    // one side fills its last points and the other does not
                    // answer.
                    if stone != game.turn() {
                        assert!(game.moves().len() > 200, "{}", master.file);
                        game.play(Move::Pass).expect("a pass");
                    }
                    assert_eq!(game.play(choice), Ok(()), "{}", master.file);
                }
            }
            assert!(game.moves().len() > 90, "{}", master.file);
            assert!(!record.outcome().is_empty(), "{}", master.file);
        }
    }

    #[test]
    fn the_list_says_what_the_records_say() {
        for master in &ALL {
            let record = sgf::read(master.text.as_bytes())
                .expect(master.file)
                .remove(0);
            assert!(record.date.starts_with(master.year), "{}", master.file);
            let (black, white) = master.players.split_once(" and ").expect("two players");
            let ends =
                |full: &str, short: &str| full.to_lowercase().ends_with(&short.to_lowercase());
            assert!(ends(&record.black, black), "{}", master.file);
            assert!(ends(&record.white, white), "{}", master.file);
            let stones = record.nodes[0].setup.len();
            for (word, count) in [("Two", 2), ("Four", 4)] {
                if master.note.contains(word) {
                    assert_eq!(stones, count, "{}", master.file);
                }
            }
            let noted = record.nodes.iter().any(|node| !node.comment.is_empty());
            let known = master.file == "ear-reddening-1846";
            assert_eq!(
                noted,
                known || master.note.contains("With notes"),
                "{}",
                master.file
            );
        }
    }
}
