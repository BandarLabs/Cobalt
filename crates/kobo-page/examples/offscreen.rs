//! Render a self-contained document to a binary PPM on stdout.
use kobo_page::{
    net::Offline,
    render::{FontBook, Painter, Window},
    LivePage, Options, Status,
};
use std::{
    io::{self, Write},
    rc::Rc,
    time::Duration,
};

fn main() -> io::Result<()> {
    let options = Options {
        width: 320,
        height: 120,
        online: false,
        book: Some(Rc::new(FontBook::new())),
        ..Options::default()
    };
    let mut page = LivePage::new("https://example.test/", options, Box::new(Offline::new()));
    page.read(
        r#"<!doctype html><style>
        body { margin: 24px; background: #183349; color: white; font: 24px sans-serif }
        </style><body><p></p><script>
        document.querySelector('p').textContent = 'Hello from Smalt';
        document.title = 'Rendered';
        </script>"#,
    );
    page.end();
    if !matches!(page.run(Duration::from_secs(3)), Status::Idle)
        || page.title().as_deref() != Some("Rendered")
    {
        return Err(io::Error::other("script did not finish"));
    }
    let window = Window {
        top: 0.0,
        width: 320,
        height: 120,
        scale: 1.0,
        fixed: true,
        stuck: true,
        color: true,
    };
    let mut painter = Painter::new();
    let pixels = page
        .paint_window(&mut painter, window, 320 * 120 * 3)
        .ok_or_else(|| io::Error::other("no picture"))?;
    let mut out = io::stdout().lock();
    write!(out, "P6\n{} {}\n255\n", pixels.width, pixels.height)?;
    out.write_all(&pixels.data)
}
