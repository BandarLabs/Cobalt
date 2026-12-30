//! The reader as a USB keyboard. Only a local tap can send a report.
//! There is no text buffer, paste facility or remote command for this mode.
use super::{centered, inset, rect, FontSize};
use kobo_hal::touch::TouchEvent;
use kobo_ui::{
    keyboard::{self, Keyboard},
    ActionId, Rect, Surface,
};
use std::{fs, io::Write};

pub(super) struct Keys {
    layout: Keyboard,
    taps: std::sync::mpsc::SyncSender<[u8; 8]>,
}

impl Keys {
    pub(super) fn open() -> Option<Self> {
        Self::connect(kobo_abi::cable::open_keyboard().ok()?)
    }

    fn connect(mut port: fs::File) -> Option<Self> {
        // FunctionFS can wait for the host even with O_NONBLOCK. Keep that
        // wait off the panel thread so Close and unplug always work.
        kobo_abi::set_nonblocking(&port).ok()?;
        let (taps, input) = std::sync::mpsc::sync_channel::<[u8; 8]>(1);
        std::thread::Builder::new()
            .name("keyboard-tap".into())
            .spawn(move || {
                for report in input {
                    if !matches!(port.write(&report), Ok(8))
                        || !matches!(port.write(&[0; 8]), Ok(8))
                    {
                        break;
                    }
                }
                let _ = port.write(&[0; 8]);
            })
            .ok()?;
        Some(Self {
            layout: Keyboard::new(),
            taps,
        })
    }

    pub(super) fn draw(&self, screen: &mut Surface) {
        let mut canvas = Surface::new(screen.height, screen.width);
        let (w, h) = (canvas.width as i32, canvas.height as i32);
        let margin = w / 48;
        kobo_ui::draw_text(
            &mut canvas,
            "USB keyboard",
            margin,
            (h / 8 - FontSize::Title.line_height()) / 2,
            FontSize::Title,
            0,
            rect(0, 0, w, h / 8),
        );
        for (area, name, title, selected) in keys(&self.layout, screen.height, screen.width) {
            let size = if name == "close" {
                FontSize::Body
            } else {
                let radius = w / 90;
                canvas.invert_rounded(area, radius);
                if !selected {
                    let mut inside = inset(area, 2, 2);
                    inside.height -= 2;
                    canvas.invert_rounded(inside, radius - 2);
                }
                if title.chars().count() == 1 {
                    FontSize::Heading
                } else {
                    FontSize::Body
                }
            };
            centered(
                &mut canvas,
                area,
                &title,
                size,
                if selected { 255 } else { 0 },
            );
        }
        for (y, row) in screen.pixels.chunks_exact_mut(screen.width).enumerate() {
            for (x, value) in row.iter_mut().rev().enumerate() {
                *value = canvas.pixels[x * canvas.width + y];
            }
        }
    }

    pub(super) fn touch(&mut self, event: TouchEvent, w: usize, h: usize) -> bool {
        let TouchEvent::Up { x, y } = event else {
            return true;
        };
        let Some((_, name, _, _)) = keys(&self.layout, h, w)
            .into_iter()
            .find(|(r, ..)| r.contains(y as i32, w as i32 - 1 - x as i32))
        else {
            return true;
        };
        if name == "close" {
            return false;
        }
        let Some((modifier, usage)) = press(&mut self.layout, &name) else {
            return true;
        };
        self.taps
            .try_send([modifier, 0, usage, 0, 0, 0, 0, 0])
            .is_ok()
    }
}

fn keys(layout: &Keyboard, w: usize, h: usize) -> Vec<(Rect, String, String, bool)> {
    let (w, h) = (w as i32, h as i32);
    let mut result = vec![(
        rect(w * 5 / 6, 0, w / 6, h / 8),
        "close".into(),
        "Close  ×".into(),
        false,
    )];
    let margin = w / 60;
    let gap = w / 215;
    let width = w - 2 * margin;
    let pitch = (h - h / 8 - margin) / 5;
    // Horizontal positions in half-key units, including the home row inset.
    let mut add = |row: i32, col: i32, span: i32, name: String, title: &str, on: bool| {
        let area = rect(
            margin + width * col / 20,
            h / 8 + row * pitch,
            width * span / 20,
            pitch,
        );
        result.push((inset(area, gap, gap), name, title.to_string(), on));
    };
    let rows = layout.keys("Enter");
    let numbers = if rows[3][0].label == "abc" {
        "_+<>[]{}|~"
    } else {
        "1234567890"
    };
    for (j, c) in numbers.chars().enumerate() {
        add(0, j as i32 * 2, 2, c.to_string(), &c.to_string(), false);
    }
    for (i, buttons) in rows.iter().take(3).enumerate() {
        let mut col = i32::from(buttons.len() == 9 && i == 1);
        for k in buttons {
            let span = if i == 2
                && buttons.len() == 9
                && matches!(k.name.as_str(), keyboard::SHIFT | keyboard::BACKSPACE)
            {
                3
            } else {
                2
            };
            let title = match k.name.as_str() {
                keyboard::SHIFT => "⇧",
                keyboard::BACKSPACE => "⌫",
                _ => &k.label,
            };
            add(i as i32 + 1, col, span, k.name.clone(), title, k.selected);
            col += span;
        }
    }
    add(
        4,
        0,
        2,
        keyboard::LAYER.into(),
        if rows[3][0].label == "abc" {
            "abc"
        } else {
            "#+="
        },
        false,
    );
    add(4, 2, 2, "tab".into(), "Tab", false);
    add(4, 4, 5, keyboard::SPACE.into(), "space", false);
    for (i, key) in ["←", "↑", "↓", "→"].into_iter().enumerate() {
        add(4, 9 + i as i32 * 2, 2, key.into(), key, false);
    }
    add(4, 17, 3, keyboard::ENTER.into(), "Enter", true);
    result
}

fn press(layout: &mut Keyboard, name: &str) -> Option<(u8, u8)> {
    let code = match name {
        "tab" => 43,
        "←" => 80,
        "→" => 79,
        "↑" => 82,
        "↓" => 81,
        single if single.len() == 1 => return usage(single.chars().next()?),
        keyboard::BACKSPACE => 42,
        keyboard::ENTER => 40,
        _ => {
            layout.press(ActionId::from_name(name))?;
            let c = layout.take().chars().next()?;
            return usage(c);
        }
    };
    Some((0, code))
}

// Physical US key positions. The computer applies its own keyboard layout.
fn usage(c: char) -> Option<(u8, u8)> {
    const PLAIN: &str = "abcdefghijklmnopqrstuvwxyz1234567890\n\x1b\x08\t -=[]\\\0;'\x60,./";
    const SHIFT: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ!@#$%^&*()\0\0\0\0\0_+{}|\0:\"~<>?";
    if !c.is_ascii() || c.is_control() {
        return None;
    }
    for (modifier, table) in [(0, PLAIN), (2, SHIFT)] {
        if let Some(i) = table.find(c) {
            return Some((modifier, i as u8 + 4));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::Read,
        os::unix::{io::OwnedFd, net::UnixStream},
    };

    #[test]
    fn a_tap_sends_one_press_and_release_and_close_leaves_no_keys_held() {
        let (port, mut computer) = UnixStream::pair().unwrap();
        let mut keyboard = Keys::connect(fs::File::from(OwnedFd::from(port))).unwrap();
        assert!(keyboard.touch(TouchEvent::Down { x: 670, y: 90 }, 1072, 1448));
        assert!(keyboard.touch(TouchEvent::Up { x: 670, y: 90 }, 1072, 1448));
        assert!(!keyboard.touch(TouchEvent::Up { x: 1000, y: 1340 }, 1072, 1448));
        drop(keyboard);
        let mut reports = Vec::new();
        computer.read_to_end(&mut reports).unwrap();
        let mut expected = [0; 24];
        expected[2] = 20; // Q, followed by releases on tap and close.
        assert_eq!(reports, expected);
    }

    #[test]
    fn reports_physical_keys_and_one_shot_shift() {
        let mut k = Keyboard::new();
        assert_eq!(press(&mut k, keyboard::SHIFT), None);
        assert_eq!(press(&mut k, &keyboard::key_name(0, 0)), Some((2, 20)));
        assert_eq!(press(&mut k, &keyboard::key_name(0, 0)), Some((0, 20)));
        assert_eq!(press(&mut k, keyboard::SPACE), Some((0, 44)));
        assert_eq!(usage('?'), Some((2, 56)));
        assert_eq!(usage('!'), Some((2, 30)));
        for c in ' '..='~' {
            assert!(usage(c).is_some(), "{c}");
        }
        assert!(k.is_empty());
    }
}
