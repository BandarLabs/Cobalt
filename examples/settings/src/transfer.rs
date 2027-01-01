//! Help for the two ways to get something onto the reader. Only the two
//! small illustrations are pictures. The headings and instructions reflow.
use super::{page_controls, Settings, PRINTER_LABEL, WIFI};
use kobo_sdk::{BandAlign, Context, PictureHandle, Screen, ScreenBuilder, SlotWidth, TilePicture};

#[derive(Clone, Copy)]
enum Icon {
    Send,
    Print,
    Cable,
}

impl Icon {
    fn picture(self) -> TilePicture {
        TilePicture::new(PictureHandle(0x5000 + self as u32), 72, 72)
    }

    fn publish(self, context: &mut Context) -> bool {
        // Thin outlines on a six-millimetre square. Reuse the same handles
        // when the guide is opened again.
        let mut pixels = vec![255; 72 * 72];
        let mut outline = |x: usize, y: usize, w: usize, h: usize| {
            for row in 0..h {
                let start = (y + row) * 72 + x;
                pixels[start..start + w].fill(34);
                if w > 6 && row >= 3 && row + 3 < h {
                    pixels[start + 3..start + w - 3].fill(255);
                }
            }
        };
        match self {
            Self::Send => {
                outline(4, 11, 48, 41);
                outline(14, 49, 3, 11);
                outline(7, 58, 26, 3);
                outline(38, 23, 29, 40);
                outline(49, 55, 7, 3);
            }
            Self::Print => {
                outline(16, 7, 40, 22);
                outline(5, 22, 62, 31);
                outline(52, 30, 6, 3);
                outline(16, 40, 40, 25);
                outline(24, 48, 24, 3);
                outline(24, 55, 16, 3);
            }
            Self::Cable => {
                outline(24, 5, 24, 18);
                outline(18, 20, 36, 27);
                outline(35, 47, 3, 20);
            }
        }
        let picture = self.picture();
        context
            .put_picture(picture.handle, picture.source.0, picture.source.1, pixels)
            .is_some()
    }

    fn heading(self, screen: ScreenBuilder, title: &'static str) -> ScreenBuilder {
        type Slot = Box<dyn FnOnce(ScreenBuilder) -> ScreenBuilder>;
        let slots: [(SlotWidth, Slot); 2] = [
            (
                SlotWidth::Fixed(60),
                Box::new(move |s| s.unframed_picture(self.picture(), 6)),
            ),
            (
                SlotWidth::Fill,
                Box::new(move |s| s.heading_at_level(2, title)),
            ),
        ];
        screen.band(BandAlign::Middle, slots)
    }
}

struct Part(Option<(Icon, &'static str)>, &'static str);

const SEND: Part = Part(
    Some((Icon::Send, "Send to Kobo")),
    "In Cobalt on your computer, choose Send to Kobo. Drop a file or paste a link. Open it from Home on your reader.",
);
const PRINT: Part = Part(
    Some((Icon::Print, PRINTER_LABEL)),
    "Your Kobo acts as a virtual printer on your Wi-Fi network. It saves pages in Library → Printed.",
);
const CABLE: Part = Part(
    Some((Icon::Cable, "Using a cable")),
    "You can also copy books to your Kobo over USB.",
);
const SETUP: Part = Part(None, "Turn on Print to Kobo in Wi-Fi settings. Keep your reader awake and both devices on the same trusted network.");
const READY: Part = Part(None, "Print to Kobo is on. Keep your reader awake and both devices on the same trusted Wi-Fi network.");
const CHOOSE: Part = Part(
    None,
    "On your phone or laptop, open a document or web page. Choose Print and select your Kobo.",
);
const APPROVE: Part = Part(None, "Only approve requests if you recognise the sender.");

impl Settings {
    fn transfer_parts(&self) -> &'static [Part] {
        match self.printer {
            _ if !self.can_print() => &[SEND, CABLE],
            Some(true) => &[SEND, PRINT, READY, CHOOSE, APPROVE],
            _ => &[SEND, PRINT, SETUP, CHOOSE, APPROVE],
        }
    }

    pub(super) fn transfer(&mut self, context: &mut Context) -> Screen {
        let pages = self.transfer_pages(context);
        let page = self.transfer_page.min(pages.len() - 1);
        let parts = self.transfer_parts();
        for &index in &pages[page] {
            if let Some((icon, _)) = parts[index].0 {
                let sent = &mut self.transfer_icons[icon as usize];
                if !*sent {
                    *sent = icon.publish(context);
                }
            }
        }
        self.transfer_screen(&pages[page], page, pages.len())
    }

    pub(super) fn transfer_pages(&self, context: &Context) -> Vec<Vec<usize>> {
        Self::fitting_parts(
            context,
            self.transfer_parts().len(),
            |parts, page, pages| self.transfer_screen(parts, page, pages),
        )
    }

    pub(super) fn transfer_screen(&self, parts: &[usize], page: usize, pages: usize) -> Screen {
        let mut screen = ScreenBuilder::new("settings-transfer")
            .top_bar("Send & print")
            .owns_back(true);
        let copy = self.transfer_parts();
        for (position, &index) in parts.iter().enumerate() {
            let Part(heading, body) = copy[index];
            if let Some((icon, title)) = heading {
                if position > 0 {
                    screen = screen.divider();
                }
                screen = icon.heading(screen, title);
            }
            screen = screen.text(body);
        }
        if self.can_print() {
            screen = screen.top_bar_action(WIFI, "Wi-Fi settings");
        }
        page_controls(screen, page, pages).build()
    }
}
