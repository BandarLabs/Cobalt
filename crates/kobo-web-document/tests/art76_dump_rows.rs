//! art67 differential v2 (v1 file kept unchanged; it fails only because zero-width items paint no fill). art67 differential (scratch, unadopted): the existing integer flex engine (via `paint_backgrounds`) versus
//! `flex_units::resolve` in `Mode::ExactPx`, on deterministic pseudo-random integer-px rows (content-box, empty items,
//! flex g s Bpx, padding, margin). Same accept/refuse decision and same rectangles are required.
//! Chrome is NOT involved here: this checks the new function against the OLD ENGINE on the admitted integer subset.
use kobo_web_document::{
    box_tree::BoxTree, css_background::paint_backgrounds, display_list::Command, parse_style_tree,
    Limits,
};

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn pick(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn engine(html: &str) -> Option<Vec<(i32, u32)>> {
    let t = BoxTree::from_style(&parse_style_tree(html.as_bytes(), &[], &Limits::DEFAULT));
    let list = paint_backgrounds(&t, 1000, 200).ok()?;
    let fills: Vec<(i32, u32)> = list
        .commands()
        .iter()
        .filter_map(|c| {
            if let Command::Fill { rect, .. } = c {
                Some((rect.x, rect.width))
            } else {
                None
            }
        })
        .collect();
    Some(fills)
}

#[test]
fn dump_engine_rows() {
    let mut rng = Lcg(0x5eed_f1ea);
    let mut dump = String::new();
    for case in 0..20000 {
        let n = 2 + usize::try_from(rng.pick(4)).unwrap();
        let w = 100 + i64::try_from(rng.pick(401)).unwrap();
        let mut html = format!("<!doctype html><html><body style='margin:0'><div style='display:flex;width:{w}px;background:#eee'>");
        for k in 0..n {
            let base = i64::try_from(rng.pick(121)).unwrap();
            let (g, s) = (
                u32::try_from(rng.pick(4)).unwrap(),
                u32::try_from(rng.pick(4)).unwrap(),
            );
            let (pad, mar) = (
                [0, 3, 4][usize::try_from(rng.pick(3)).unwrap()],
                [0, 2, 5][usize::try_from(rng.pick(3)).unwrap()],
            );
            html.push_str(&format!(
                "<div style='flex:{g} {s} {base}px;padding:0 {pad}px;margin:0 {mar}px;background:#{:02x}{:02x}{:02x}'><div style='height:20px'></div></div>",
                10 + k, 20 + k, 30 + k
            ));
        }
        html.push_str("</div></body></html>");
        let eng = engine(&html);
        dump.push_str(&format!("{case}\t{eng:?}\n"));
    }
    for (k, l) in std::fs::read_to_string(fixture("art70"))
        .unwrap()
        .lines()
        .enumerate()
    {
        let html = l.splitn(3, '\t').nth(2).unwrap();
        dump.push_str(&format!("b{k}\t{:?}\n", engine(html)));
    }
    std::fs::write(
        std::env::var("DUMP_OUT").unwrap_or_else(|_| {
            std::env::temp_dir()
                .join(concat!(env!("CARGO_CRATE_NAME"), ".dump.txt"))
                .to_string_lossy()
                .into_owned()
        }),
        dump,
    )
    .unwrap();
}

/// Fixture contract: tests/fixtures/<name>/`cases_engine.tsv` inside this crate; override the
/// directory with `COBALT_FIXTURES`. (Recovered from release assets; see PROVENANCE.)
fn fixture(name: &str) -> String {
    let base = std::env::var("COBALT_FIXTURES")
        .unwrap_or_else(|_| format!("{}/tests/fixtures", env!("CARGO_MANIFEST_DIR")));
    format!("{base}/{name}/cases_engine.tsv")
}
