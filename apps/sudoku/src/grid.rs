//! What every nine by nine puzzle here has in common: its squares, its grades,
//! and how a row of digits is written down.

pub const CELLS: usize = 81;
/// How many changes Undo can take back.
pub const HISTORY: usize = 64;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Level {
    Easy,
    Medium,
    Hard,
}
impl Level {
    pub const ALL: [Self; 3] = [Self::Easy, Self::Medium, Self::Hard];
    pub const fn name(self) -> &'static str {
        match self {
            Self::Easy => "Easy",
            Self::Medium => "Medium",
            Self::Hard => "Hard",
        }
    }
    pub fn key(self) -> String {
        self.name().to_ascii_lowercase()
    }
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|level| level.key() == name)
    }
    pub const fn index(self) -> usize {
        self as usize
    }
}

pub fn digits(value: &str) -> Option<[u8; CELLS]> {
    if value.len() != CELLS || !value.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    value
        .bytes()
        .map(|c| c - b'0')
        .collect::<Vec<_>>()
        .try_into()
        .ok()
}

pub fn digit_text(values: &[u8; CELLS]) -> String {
    values.iter().map(|n| char::from(b'0' + n)).collect()
}

/// The action a tap on a square raises, the same on either board.
pub fn cell_name(cell: usize) -> String {
    format!("cell-{cell}")
}

/// The action a digit key raises.
pub fn digit_name(digit: u8) -> String {
    format!("digit-{digit}")
}
