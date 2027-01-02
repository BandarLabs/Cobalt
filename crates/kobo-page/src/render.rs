//! Offscreen rendering for hosts that need a single window at a time.
use crate::LivePage;
use kobo_paint::raster::Bands;
pub use kobo_paint::{
    raster::{Painter, Pixels, Window},
    FontBook,
};

impl LivePage {
    /// Paint a window into tightly packed RGB or grayscale bytes, in row order.
    /// Supply a font book in [`crate::Options`] and keep the painter between
    /// frames to reuse glyphs. The height and width are in output pixels.
    ///
    /// Returns `None` for invalid geometry, a missing scene or an output over
    /// `max_bytes`. This limit covers the returned buffer only. For repeated
    /// scrolling over one scene, use [`LivePage::scene`] and reuse its bands.
    pub fn paint_window(
        &mut self,
        painter: &mut Painter,
        window: Window,
        max_bytes: usize,
    ) -> Option<Pixels> {
        let bytes = (window.width as usize)
            .checked_mul(window.height as usize)?
            .checked_mul(if window.color { 3 } else { 1 })?;
        let bottom = window.top + window.height as f32 / window.scale;
        if bytes == 0
            || bytes > max_bytes.min(isize::MAX as usize)
            || window.width > i32::MAX as u32
            || window.height > i32::MAX as u32
            || window.scale <= 0.0
            || !(window.top * window.scale).is_finite()
            || !bottom.is_finite()
            || bottom <= window.top
        {
            return None;
        }
        let mut scene = self.scene()?;
        self.develop_at(&mut scene, window.top, bottom, window.scale, window.stuck);
        let pixels = painter.paint(&scene, &Bands::of(&scene), &self.fonts(), window);
        (pixels.data.len() == bytes).then_some(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{net::Offline, Options, Status};
    use std::{rc::Rc, time::Duration};

    const VIEW: Window = Window {
        width: 64,
        height: 32,
        top: 0.0,
        scale: 1.0,
        fixed: true,
        stuck: true,
        color: true,
    };

    fn page() -> LivePage {
        let options = Options {
            width: 64,
            height: 32,
            online: false,
            book: Some(Rc::new(FontBook::new())),
            ..Options::default()
        };
        let mut page = LivePage::new("https://example.test/", options, Box::new(Offline::new()));
        page.read(
            "<body style='margin:0'><div style='height:16px;background:red'></div>\
                   <div style='height:16px;background:black'></div>",
        );
        page.end();
        assert!(matches!(page.run(Duration::from_secs(3)), Status::Idle));
        page
    }

    #[test]
    fn paints_script_changes_and_a_scaled_gray_strip() {
        let mut page = page();
        let mut painter = Painter::new();
        let rgb = 64 * 32 * 3;
        let first = page.paint_window(&mut painter, VIEW, rgb).unwrap();
        assert_eq!(&first.data[..3], &[255, 0, 0]);
        page.eval("document.querySelector('div').style.background='blue'")
            .unwrap();
        let second = page.paint_window(&mut painter, VIEW, rgb).unwrap();
        assert_eq!(&second.data[..3], &[0, 0, 255]);
        let strip = Window {
            top: 16.0,
            scale: 2.0,
            color: false,
            ..VIEW
        };
        let gray = page.paint_window(&mut painter, strip, 64 * 32).unwrap();
        assert_eq!(gray.data, vec![0; 64 * 32]);
    }

    #[test]
    fn rejects_oversize_or_invalid_windows() {
        let mut page = page();
        let mut painter = Painter::new();
        assert!(page
            .paint_window(&mut painter, VIEW, 64 * 32 * 3 - 1)
            .is_none());
        for view in [
            Window { width: 0, ..VIEW },
            Window {
                width: u32::MAX,
                height: u32::MAX,
                ..VIEW
            },
            Window { scale: 0.0, ..VIEW },
            Window {
                scale: f32::NAN,
                ..VIEW
            },
            Window {
                top: f32::INFINITY,
                ..VIEW
            },
        ] {
            assert!(page.paint_window(&mut painter, view, usize::MAX).is_none());
        }
    }
}
