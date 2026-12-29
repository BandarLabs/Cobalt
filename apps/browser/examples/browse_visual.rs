//! Paint static WPT pages using the same `LivePage` and rasterizer as Browse.
//! The benchmark driver sends length-prefixed documents, never filesystem paths.
use kobo_page::{net::Offline, LivePage, Options, Status};
use kobo_paint::raster::{Bands, Painter, Window};
use std::io::{self, Read, Write};
use std::rc::Rc;
use std::time::Duration;

fn paint(body: &[u8], xml: bool) -> Option<Vec<u8>> {
    let options = Options {
        width: 800,
        height: 600,
        scale: 1.0,
        scripting: false,
        book: Some(Rc::new(kobo_paint::FontBook::new())),
        ..Options::default()
    };
    let mut page = LivePage::new("https://bench.test/", options, Box::new(Offline::new()));
    if xml {
        page.set_type("application/xhtml+xml");
    }
    page.read_bytes(body);
    page.end();
    if !matches!(page.run(Duration::from_secs(3)), Status::Idle) {
        return None;
    }
    let mut scene = page.scene()?;
    page.develop(&mut scene, 0.0, 600.0);
    let window = Window {
        top: 0.0,
        width: 800,
        height: 600,
        scale: 1.0,
        fixed: true,
        stuck: true,
        color: true,
    };
    let mut painter = Painter::new();
    let pixels = painter.paint(&scene, &Bands::of(&scene), &page.fonts(), window);
    Some(pixels.data)
}

fn main() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut header = [0; 5];
    while input.read(&mut header[..1])? != 0 {
        input.read_exact(&mut header[1..])?;
        let size = u32::from_be_bytes([header[1], header[2], header[3], header[4]]);
        if size > 2 << 20 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut body = vec![0; size as usize];
        input.read_exact(&mut body)?;
        let result = paint(&body, header[0] != 0).unwrap_or_default();
        output.write_all(&u32::try_from(result.len()).unwrap().to_be_bytes())?;
        output.write_all(&result)?;
        output.flush()?;
    }
    Ok(())
}
