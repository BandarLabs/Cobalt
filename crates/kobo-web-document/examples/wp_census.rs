fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let bytes = std::fs::read(&a[0]).unwrap();
    let sheets: Vec<Vec<u8>> = a[1..].iter().map(|p| std::fs::read(p).unwrap()).collect();
    let ((normal, _), _, _) = kobo_web_document::basic_page::normalize_for_basic_full(&bytes, 800);
    let filtered: Vec<_> = sheets
        .iter()
        .map(|s| kobo_web_document::basic_page::prefilter_linked_sheet_for_basic(&normal, s, 800).0)
        .collect();
    if std::env::var("WP_NOFILTER").is_ok() {
        kobo_web_document::style_tree::NECESSARY_FILTER
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }
    let t0 = std::time::Instant::now();
    let tree = kobo_web_document::parse_basic_style_tree(
        &normal,
        &filtered,
        &kobo_web_document::Limits::DEFAULT,
        kobo_web_document::MediaContext::new(430)
            .map(kobo_web_document::MediaContext::with_light_scheme),
        kobo_web_document::SupplyBudget {
            max_linked_sheets: 16,
            max_sheet_bytes: 512 * 1024,
            max_aggregate_bytes: 4 * 1024 * 1024,
        },
        None,
    );
    eprintln!(
        "{:?} truncated={} unsupported={} nodes={}",
        t0.elapsed(),
        tree.truncated,
        tree.unsupported,
        tree.nodes.len()
    );
    eprintln!("{:?}", tree.diagnostics);
    if let Ok(path) = std::env::var("WP_DUMP") {
        use std::io::Write;
        let mut f = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
        for n in &tree.nodes {
            writeln!(f, "{:?}|{:?}|{:?}|{:?}", n.tag, n.text, n.parent, n.style).unwrap();
        }
    }
}
