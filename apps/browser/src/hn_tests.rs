//! Real-page dumps through the shipped `PageMode` route. Ignored by default.
use crate::page_mode::PageMode;

/// `KOBO_DUMP_DIR` holds page.html and sheet-N.css; `KOBO_DUMP_OUT` is the PNG prefix.
#[test]
#[ignore]
fn dump_real_page_through_page_mode() {
    kobo_text::install(kobo_ui::CLARA_BW_METRICS).expect("fonts");
    let dir = std::env::var("KOBO_DUMP_DIR").expect("KOBO_DUMP_DIR");
    let out = std::env::var("KOBO_DUMP_OUT").expect("KOBO_DUMP_OUT");
    let html = std::fs::read(format!("{dir}/page.html")).unwrap();
    let sheets: Vec<Vec<u8>> = (0..)
        .map_while(|n| std::fs::read(format!("{dir}/sheet-{n}.css")).ok())
        .collect();
    let mode =
        PageMode::build_zoom_with_sheets(&html, &sheets, "t", &kobo_ui::CLARA_BW_METRICS, 100)
            .expect("page mode");
    let (w, h) = mode.view.screen_device_px();
    eprintln!("pages={} px={w}x{h}", mode.view.pages());
    for page in 0..mode.view.pages().min(6) {
        let rgb = mode.view.raster_page_rgb(page);
        std::fs::write(
            format!("{out}-{page}.png"),
            kobo_image::encode_png_rgb(w, h, &rgb).unwrap(),
        )
        .unwrap();
    }
}

/// Resource-backed HN path probe. Keeps its full census next to pixels, no completeness claim.
#[test]
#[ignore]
fn dump_resource_page_through_page_mode() {
    kobo_text::install(kobo_ui::CLARA_BW_METRICS).expect("fonts");
    let dir = std::env::var("KOBO_DUMP_DIR").expect("dir");
    let out = std::env::var("KOBO_DUMP_OUT").expect("out");
    let html = std::fs::read(format!("{dir}/page.html")).unwrap();
    let sheet = std::fs::read(format!("{dir}/sheet-0.css")).unwrap();
    let mut external = crate::page_images::External::new();
    if let Ok(logo) = std::fs::read(format!("{dir}/y18.svg")) {
        external.insert("y18.svg".into(), logo);
    }
    external.insert(
        "triangle.svg".into(),
        std::fs::read(format!("{dir}/triangle.svg")).unwrap(),
    );
    let mode = PageMode::build_zoom_with_resources(
        &html,
        &[sheet],
        &external,
        "HN",
        &kobo_ui::CLARA_BW_METRICS,
        100,
    )
    .expect("mode");
    let (w, h) = mode.view.screen_device_px();
    let rgb = mode.view.raster_page_rgb(0);
    std::fs::write(
        format!("{out}.png"),
        kobo_image::encode_png_rgb(w, h, &rgb).unwrap(),
    )
    .unwrap();
    std::fs::write(
        format!("{out}-census.txt"),
        format!(
            "{:#?}\nbackground_bitmaps={}\npages={}\n",
            mode.view.stats(),
            mode.view.bg_bitmaps.len(),
            mode.view.pages()
        ),
    )
    .unwrap();
}
