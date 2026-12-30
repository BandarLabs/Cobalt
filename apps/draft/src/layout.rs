//! Draft receives the US character at a key's position, including Shift.
//! Translate it only when writing. Leave shortcuts and the panel keyboard
//! alone, and never translate a manuscript or a title read from storage.
use kobo_sdk::{Key, KeyPress};
use unicode_normalization::char::compose;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout {
    pub id: &'static str,
    pub label: &'static str,
    plain: &'static str,
    shifted: &'static str,
    dead: &'static str,
    // US key and character produced with AltGr, in pairs. The protocol
    // reports both Alt keys as Alt.
    alt: &'static [(char, char)],
}

const PLAIN: &str = "`1234567890-=qwertyuiop[]asdfghjkl;'\\zxcvbnm,./";
const SHIFT: &str = "~!@#$%^&*()_+QWERTYUIOP{}ASDFGHJKL:\"|ZXCVBNM<>?";
pub const US: Layout = Layout {
    id: "us",
    label: "US English",
    plain: PLAIN,
    shifted: SHIFT,
    dead: "",
    alt: &[],
};

const NORDIC: &[(char, char)] = &[
    ('2', '@'),
    ('3', '£'),
    ('4', '$'),
    ('5', '€'),
    ('7', '{'),
    ('8', '['),
    ('9', ']'),
    ('0', '}'),
    ('-', '\\'),
    ('e', '€'),
    (']', '~'),
];

#[rustfmt::skip]
pub const LAYOUTS: &[Layout] = &[
    US,
    Layout {
        id: "us-intl", label: "US International", dead: "'\"`^~",
        alt: &[('a','á'),('A','Á'),('e','é'),('E','É'),('i','í'),('I','Í'),('o','ó'),('O','Ó'),
               ('u','ú'),('U','Ú'),('n','ñ'),('N','Ñ'),('c','©'),(',', 'ç'),('<','Ç'),('s','ß'),
               ('5','€'),('1','¡'),('/','¿'),('q','ä'),('Q','Ä'),('y','ü'),('Y','Ü'),('p','ö'),('P','Ö')],
        ..US
    },
    Layout {
        id: "gb", label: "UK English",
        plain:   "`1234567890-=qwertyuiop[]asdfghjkl;'#zxcvbnm,./",
        shifted: "¬!\"£$%^&*()_+QWERTYUIOP{}ASDFGHJKL:@~ZXCVBNM<>?",
        dead: "", alt: &[('4','€'),('`','|'),('\\','\\'),('|','|')],
    },
    Layout {
        id: "fr", label: "French · AZERTY",
        plain:   "²&é\"'(-è_çà)=azertyuiop^$qsdfghjklmù*wxcvbn,;:!",
        shifted: "~1234567890°+AZERTYUIOP¨£QSDFGHJKLM%µWXCVBN?./§",
        dead: "^¨", alt: &[('2','~'),('3','#'),('4','{'),('5','['),('6','|'),('7','`'),('8','\\'),
                           ('9','^'),('0','@'),('-',']'),('=','}'),('e','€'),('o','œ'),('O','Œ'),('q','æ'),('Q','Æ')],
    },
    Layout {
        id: "de", label: "German · QWERTZ",
        plain:   "^1234567890ß´qwertzuiopü+asdfghjklöä#yxcvbnm,.-",
        shifted: "°!\"§$%&/()=?`QWERTZUIOPÜ*ASDFGHJKLÖÄ'YXCVBNM;:_",
        dead: "^´`", alt: &[('q','@'),('e','€'),('7','{'),('8','['),('9',']'),('0','}'),('-','\\'),(']','~'),('m','µ')],
    },
    Layout {
        id: "es", label: "Spanish · Spain",
        plain:   "º1234567890'¡qwertyuiop`+asdfghjklñ´çzxcvbnm,.-",
        shifted: "ª!\"·$%&/()=?¿QWERTYUIOP^*ASDFGHJKLÑ¨ÇZXCVBNM;:_",
        dead: "`^´¨", alt: &[('`','\\'),('1','|'),('2','@'),('3','#'),('4','~'),('e','€'),('[','['),(']',']'),('\'','{'),('\\','}')],
    },
    Layout {
        id: "it", label: "Italian",
        plain:   "\\1234567890'ìqwertyuiopè+asdfghjklòàùzxcvbnm,.-",
        shifted: "|!\"£$%&/()=?^QWERTYUIOPé*ASDFGHJKLç°§ZXCVBNM;:_",
        dead: "", alt: &[('e','€'),(';','@'),('\'','#'),('[','['),(']',']'),('{','{'),('}','}')],
    },
    Layout {
        id: "pt", label: "Portuguese · Portugal",
        plain:   "\\1234567890'«qwertyuiop+´asdfghjklçº~zxcvbnm,.-",
        shifted: "|!\"#$%&/()=?»QWERTYUIOP*`ASDFGHJKLÇª^ZXCVBNM;:_",
        dead: "´`~^", alt: &[('2','@'),('e','€'),('7','{'),('8','['),('9',']'),('0','}')],
    },
    Layout {
        id: "br", label: "Portuguese · Brazil",
        plain:   "'1234567890-=qwertyuiop´[asdfghjklç~]zxcvbnm,.;",
        shifted: "\"!@#$%¨&*()_+QWERTYUIOP`{ASDFGHJKLÇ^}ZXCVBNM<>:",
        dead: "´`¨~^", alt: &[('q','/'),('w','?'),('e','°'),(']','ª'),('\\','º')],
    },
    Layout {
        id: "pl", label: "Polish · Programmers",
        alt: &[('a','ą'),('A','Ą'),('c','ć'),('C','Ć'),('e','ę'),('E','Ę'),('l','ł'),('L','Ł'),
               ('n','ń'),('N','Ń'),('o','ó'),('O','Ó'),('s','ś'),('S','Ś'),('x','ź'),('X','Ź'),('z','ż'),('Z','Ż')],
        ..US
    },
    Layout {
        id: "se", label: "Swedish / Finnish",
        plain:   "§1234567890+´qwertyuiopå¨asdfghjklöä'zxcvbnm,.-",
        shifted: "½!\"#¤%&/()=?`QWERTYUIOPÅ^ASDFGHJKLÖÄ*ZXCVBNM;:_",
        dead: "´`¨^", alt: NORDIC,
    },
    Layout {
        id: "dk", label: "Danish",
        plain:   "½1234567890+´qwertyuiopå¨asdfghjklæø'zxcvbnm,.-",
        shifted: "§!\"#¤%&/()=?`QWERTYUIOPÅ^ASDFGHJKLÆØ*ZXCVBNM;:_",
        dead: "´`¨^", alt: NORDIC,
    },
    Layout {
        id: "no", label: "Norwegian",
        plain:   "|1234567890+\\qwertyuiopå¨asdfghjkløæ'zxcvbnm,.-",
        shifted: "§!\"#¤%&/()=?`QWERTYUIOPÅ^ASDFGHJKLØÆ*ZXCVBNM;:_",
        dead: "`¨^", alt: NORDIC,
    },
    Layout {
        id: "tr", label: "Turkish · Q",
        plain:   "\"1234567890*-qwertyuıopğüasdfghjklşi,zxcvbnmöç.",
        shifted: "é!'^+%&/()=?_QWERTYUIOPĞÜASDFGHJKLŞİ;ZXCVBNMÖÇ:",
        dead: "", alt: &[('q','@'),('e','€'),('3','#'),('4','$'),('7','{'),('8','['),('9',']'),('0','}'),('-','\\'),('=','|')],
    },
    Layout {
        id: "gr", label: "Greek",
        plain:   "`1234567890-=;ςερτυθιοπ[]ασδφγηξκλ´'\\ζχψωβνμ,./",
        shifted: "~!@#$%^&*()_+:ΣΕΡΤΥΘΙΟΠ{}ΑΣΔΦΓΗΞΚΛ¨\"|ΖΧΨΩΒΝΜ<>?",
        dead: "´¨", alt: &[('e','€')],
    },
    Layout {
        id: "ru", label: "Russian",
        plain:   "ё1234567890-=йцукенгшщзхъфывапролджэ\\ячсмитьбю.",
        shifted: "Ё!\"№;%:?*()_+ЙЦУКЕНГШЩЗХЪФЫВАПРОЛДЖЭ/ЯЧСМИТЬБЮ,",
        ..US
    },
    Layout {
        id: "ua", label: "Ukrainian",
        plain:   "'1234567890-=йцукенгшщзхїфівапролджєґячсмитьбю.",
        shifted: "ʼ!\"№;%:?*()_+ЙЦУКЕНГШЩЗХЇФІВАПРОЛДЖЄҐЯЧСМИТЬБЮ,",
        ..US
    },
];

pub fn by_id(id: &str) -> Option<Layout> {
    LAYOUTS.iter().copied().find(|layout| layout.id == id)
}

impl Layout {
    fn map(self, key: char) -> char {
        if self.id == US.id {
            return key;
        }
        let mapped = PLAIN
            .find(key)
            .and_then(|i| self.plain.chars().nth(i))
            .or_else(|| SHIFT.find(key).and_then(|i| self.shifted.chars().nth(i)));
        mapped.unwrap_or(key)
    }
}

/// Only the pending accent belongs to the current editing session.
#[derive(Debug, Default)]
pub struct Composer(Option<char>);

impl Composer {
    pub fn clear(&mut self) {
        self.0 = None;
    }

    /// None leaves a key for navigation or a shortcut. An empty string
    /// consumes a key without editing anything on disk.
    pub fn input(&mut self, layout: Layout, press: KeyPress) -> Option<String> {
        if press.modifiers.command || press.modifiers.control {
            self.clear();
            return None;
        }
        let Key::Character(key) = press.key else {
            if self.0.take().is_some() && matches!(press.key, Key::Backspace | Key::Escape) {
                return Some(String::new());
            }
            return None;
        };
        let alt = press.modifiers.alt;
        let c = if alt {
            layout.alt.iter().find(|(us, _)| *us == key)?.1
        } else {
            layout.map(key)
        };
        let dead = !alt && layout.dead.contains(c);
        let Some(accent) = self.0.take() else {
            if dead {
                self.0 = Some(c);
                return Some(String::new());
            }
            return Some(c.to_string());
        };
        if c == ' ' || accent == c {
            return Some(accent.to_string());
        }
        if dead {
            self.0 = Some(c);
            return Some(accent.to_string());
        }
        let mark = match accent {
            '\'' | '´' => '\u{301}',
            '`' => '\u{300}',
            '^' => '\u{302}',
            '~' => '\u{303}',
            '"' | '¨' => '\u{308}',
            _ => unreachable!("unknown accent"),
        };
        let combined = match (accent, c) {
            ('\'', 'c') => Some('ç'),
            ('\'', 'C') => Some('Ç'),
            _ => compose(c, mark),
        };
        Some(combined.map_or_else(|| format!("{accent}{c}"), |letter| letter.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_printable_position_and_accent_has_a_mapping() {
        for layout in LAYOUTS {
            assert_eq!(layout.plain.chars().count(), PLAIN.len(), "{}", layout.id);
            assert_eq!(layout.shifted.chars().count(), SHIFT.len(), "{}", layout.id);
            assert_eq!(by_id(layout.id), Some(*layout));
            for c in layout.dead.chars() {
                assert!(layout.plain.contains(c) || layout.shifted.contains(c));
            }
            for (key, expected) in layout.alt {
                let mut press = KeyPress::character(*key);
                press.modifiers.alt = true;
                assert_eq!(
                    Composer::default().input(*layout, press),
                    Some(expected.to_string())
                );
                press.modifiers.control = true;
                assert_eq!(Composer::default().input(*layout, press), None);
            }
        }
    }

    #[test]
    fn writing_uses_the_selected_physical_positions() {
        for (id, keys, expected) in [
            ("us", "'e~n", "'e~n"),
            ("us-intl", "'e~n^o", "éñô"),
            ("gb", "@#\"", "\"£@"),
            ("fr", "qwerty 2790", "azerty éèçà"),
            ("de", "zy[;'-", "yzüöäß"),
            ("es", "; 'a", "ñ á"),
            ("it", "[;'", "èòà"),
            ("pt", ";]a", "çá"),
            ("br", ";[a'o", "çáõ"),
            ("pl", "Polski", "Polski"),
            ("se", "[;'", "åöä"),
            ("dk", "[;'", "åæø"),
            ("no", "[;'", "åøæ"),
            ("tr", "iI;'", "ıIşi"),
            ("gr", ";a", "ά"),
            ("ru", "Ghbdtn", "Привет"),
            ("ua", "s]", "ії"),
        ] {
            let layout = by_id(id).unwrap();
            let mut composer = Composer::default();
            let typed: String = keys
                .chars()
                .map(|c| composer.input(layout, KeyPress::character(c)).unwrap())
                .collect();
            assert_eq!(typed, expected, "{id}");
        }
    }
}
