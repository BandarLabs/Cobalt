use super::{text_scale, with_text_scale, wrap_text, FontSize, Glyph, TextScale};

impl Glyph {
    /// Stable names shared by the computer's Deck editor and the reader.
    pub const DECK_ICONS: &[(&'static str, Self)] = &[
        ("default", Self::Grid),
        ("play", Self::Play),
        ("pause", Self::Pause),
        ("next", Self::Next),
        ("previous", Self::Previous),
        ("volume-up", Self::VolumeUp),
        ("volume-down", Self::VolumeDown),
        ("headphones", Self::Headphones),
        ("music", Self::Music),
        ("timer", Self::Clock),
        ("power", Self::Power),
        ("lock", Self::Lock),
        ("app", Self::App),
        ("web", Self::Globe),
        ("mail", Self::Mail),
        ("note", Self::Note),
        ("calendar", Self::CalendarCheck),
        ("folder", Self::Folder),
        ("terminal", Self::Terminal),
        ("test", Self::Flask),
        ("check", Self::Check),
        ("keyboard", Self::Keyboard),
        ("build", Self::Stack),
        ("status", Self::Chart),
        ("download", Self::Download),
        ("refresh", Self::Refresh),
        ("light", Self::Light),
        ("book", Self::Book),
        ("photo", Self::Photo),
        ("settings", Self::Settings),
        ("search", Self::Search),
        ("chat", Self::Chat),
    ];

    #[must_use]
    pub fn deck_icon(name: &str) -> Option<Self> {
        Self::DECK_ICONS
            .iter()
            .find_map(|&(key, icon)| (key == name).then_some(icon))
    }
}

/// Keep one line when possible. Reserve two lines for longer names before
/// dropping below the user's chosen scale.
pub(super) fn caption(
    label: &str,
    width: i32,
    height: i32,
) -> (FontSize, TextScale, Vec<String>, i32) {
    let current = text_scale();
    for scale in TextScale::STEPS
        .into_iter()
        .rev()
        .skip_while(|s| *s != current)
    {
        let fit = with_text_scale(scale, || {
            for size in [FontSize::Body, FontSize::Caption, FontSize::Terminal] {
                let lines = wrap_text(label, width, size);
                let used = i32::try_from(lines.len()).ok()? * size.line_height();
                if used <= height
                    && lines.len() <= 2
                    && (lines.len() == 1
                        || size == FontSize::Terminal
                        || super::measure_text(label, FontSize::Caption).0 > width)
                {
                    return Some((size, scale, lines, used));
                }
            }
            None
        });
        if let Some(fit) = fit {
            return fit;
        }
    }
    (
        FontSize::Terminal,
        TextScale::STEPS[0],
        vec![label.to_owned()],
        height,
    )
}
