use super::*;

fn page(size: (u32, u32)) -> Drawing {
    Drawing::blank(size)
}

fn dark(page: &Drawing, x: usize, y: usize) -> bool {
    page.surface.pixels[y * page.surface.width + x] < 128
}

#[test]
fn a_page_of_units_is_the_same_page_on_every_panel() {
    for (width, height) in [(758, 1024), (1072, 1448), (1264, 1680), (1404, 1872)] {
        let mut page = page((width, height));
        page.fill(Part::new(536, 0, 536, 100), [0; 3]);
        let half = width as usize / 2;
        assert!(!dark(&page, half - 2, 5), "{width}");
        assert!(dark(&page, half + 1, 5), "{width}");
        assert!(dark(&page, width as usize - 1, 5), "{width}");
    }
}

#[test]
fn a_link_covers_the_part_it_was_made_from_and_never_leaves_the_page() {
    let size = (1264, 1000);
    let half = Drawing::link(size, Part::new(536, 100, 536, 5000), ActionId(7));
    assert_eq!((half.x, half.x + half.width), (632, 1264));
    assert_eq!(half.y + half.height, 1000);
    assert!(half.fits(size));
}

#[test]
fn words_are_dark_on_a_pale_ground_and_pale_on_a_dark_one() {
    assert_eq!(Inks::on([51; 3]).title, [255; 3]);
    assert_eq!(Inks::on([221; 3]).title, [0; 3]);
    // Cobalt blue is dark to the eye, whatever its blue channel says.
    assert_eq!(Inks::on([0x11, 0x33, 0x88]).title, [255; 3]);
}

#[test]
fn a_bar_is_as_long_as_what_was_read_and_no_longer_than_its_place() {
    let mut page = page((1072, 200));
    page.bar(Part::new(0, 0, 1000, 10), 400, Inks::on([255; 3]));
    assert!(dark(&page, 399, 5) && !dark(&page, 401, 5));
    page.bar(Part::new(0, 50, 1000, 10), 9000, Inks::on([255; 3]));
    assert!(dark(&page, 999, 55) && !dark(&page, 1001, 55));
}

#[test]
fn days_run_down_the_week_from_monday_and_then_across() {
    let mut page = page((1072, 400));
    // A month that begins on a Sunday: its second day starts a new column.
    page.days((0, 0), (34, 29), 6, &[1, 1, 0], &[[238; 3], [0; 3]]);
    assert!(dark(&page, 10, 6 * 34 + 10));
    assert!(dark(&page, 34 + 10, 10));
    assert!(!dark(&page, 34 + 10, 34 + 10));
    assert!(!dark(&page, 10, 10), "days before the first are left blank");
}

#[test]
fn a_square_cover_is_shown_whole_and_a_books_own_is_cut_to_fill() {
    let grey = vec![0; 60 * 60];
    let art = Art {
        width: 60,
        height: 60,
        grey: &grey,
        colour: None,
    };
    let part = Part::new(0, 0, 200, 300);
    let mut whole = page((1072, 400));
    whole.jacket(part, Jacket::Whole(art), "", "");
    assert!(dark(&whole, 100, 190) && !dark(&whole, 100, 210));
    let mut cut = page((1072, 400));
    cut.jacket(part, Jacket::Own(art), "", "");
    assert!(dark(&cut, 100, 290));
}

#[test]
fn a_larger_reader_has_more_units_and_not_larger_ones() {
    let across = |width, height, ppi| {
        let metrics = DisplayMetrics::for_panel(width, height, ppi, crate::TextScale::Default);
        Room::on(&metrics, 1000).across
    };
    let clara = across(1072, 1448, 300);
    assert_eq!(clara, 1072);
    assert!(across(1264, 1680, 300) > clara);
    assert!(across(1404, 1872, 227) > across(1264, 1680, 300));
    // Files are kept at one size, whatever reader made them.
    assert_eq!(Room::from((1080, 1350)).across, 1072);
    assert_eq!(Room::fit(1072, 480, 1), 2);
    assert_eq!(Room::fit(100, 480, 1), 1);
}

#[test]
fn a_page_turns_first_and_what_stays_comes_after() {
    let mut page = page((1072, 400));
    page.keep(Part::new(0, 0, 536, 100));
    let links = page.turning();
    assert_eq!(links.len(), 2);
    assert_eq!(links[0].action, ActionId::PICTURE_TURNS);
    assert_eq!((links[0].width, links[0].height), (1072, 400));
    assert_eq!(links[1].action, ActionId::PICTURE_KEEPS);
    assert_eq!((links[1].width, links[1].height), (536, 100));
}

#[test]
fn greys_and_pale_colours_turn_and_deep_colours_stay() {
    let part = Part::new(0, 0, 100, 100);
    let stays = |colour: bool, ground| {
        let mut page = page((1072, 400));
        page.surface.chroma = colour.then(|| vec![255; 1072 * 400 * 3]);
        page.block(part, ground);
        page.turning().len() == 2
    };
    assert!(stays(true, [0x11, 0x33, 0x88]));
    assert!(!stays(true, [0xDD, 0xEE, 0xFF]));
    assert!(!stays(true, [51; 3]));
    assert!(!stays(false, [51; 3]));
}

#[test]
fn a_stencil_inks_what_it_covers_and_nothing_past_the_page() {
    let mut page = page((1072, 400));
    let grey = |page: &Drawing, x: usize, y: usize| page.surface.pixels[y * 1072 + x];
    let paper = grey(&page, 0, 0);
    // Two across and two down: all ink, none, half, all.
    page.stencil(Part::new(10, 20, 0, 0), (2, 2), &[255, 0, 128, 255], [0; 3]);
    assert_eq!(grey(&page, 10, 20), 0);
    assert_eq!(grey(&page, 11, 20), paper);
    assert!((1..paper).contains(&grey(&page, 10, 21)));
    assert_eq!(grey(&page, 11, 21), 0);
    let before = page.surface.pixels.clone();
    page.stencil(Part::new(1072, 400, 0, 0), (2, 2), &[255; 4], [0; 3]);
    assert_eq!(page.surface.pixels, before);
}

#[test]
fn a_button_that_is_off_is_paler_than_one_that_is_on() {
    let ink = |off: bool| {
        let mut page = page((1072, 400));
        let part = Part::new(40, 40, 600, 112);
        if off {
            page.button_off(part, "Install", 34);
        } else {
            page.button(part, "Install", 34, Some([0; 3]));
        }
        let all = page.surface.pixels.iter();
        all.map(|&grey| 255 - u64::from(grey)).sum::<u64>()
    };
    assert!(ink(true) > 0 && ink(true) * 3 < ink(false));
}

#[test]
fn pager_chevrons_keep_the_whole_outer_third_tappable() {
    let mut drawing = page((1072, 1448));
    let band = Part::new(0, 1200, 1072, Drawing::TURN);
    let (back, next) = drawing.turn(band, 1, 3);
    assert_eq!(back, Some(Part::new(0, 1200, 357, 100)));
    assert_eq!(next, Some(Part::new(715, 1200, 357, 100)));
    for center in [106, 966] {
        let marks = (1200..1300)
            .flat_map(|y| (center - 70..center + 70).map(move |x| (x, y)))
            .filter(|&(x, y)| dark(&drawing, x, y))
            .collect::<Vec<_>>();
        assert!(!marks.is_empty());
        assert!(marks
            .iter()
            .all(|&(x, y)| x.abs_diff(center) <= 25 && y.abs_diff(1250) <= 25));
    }
}

#[test]
fn a_list_offers_only_the_ways_there_are_and_its_bar_covers_every_page_once() {
    let part = Part::new(0, 1200, 1072, Drawing::TURN);
    let ways = |at, of| {
        let (back, more) = page((1072, 1448)).turn(part, at, of);
        (back.is_some(), more.is_some())
    };
    assert_eq!(ways(0, 3), (false, true));
    assert_eq!(ways(1, 3), (true, true));
    assert_eq!(ways(2, 3), (true, false));
    // Beside a list of seven pages, each marks the piece the one before it
    // stopped at, from the top of the bar to the foot.
    let marked_of = |at, of| {
        let mut drawn = page((1072, 1448));
        drawn.how_far(Part::new(0, 100, 1072, 1000), at, of);
        let rows: Vec<usize> = (0..1448).filter(|y| dark(&drawn, 1047, *y)).collect();
        (rows[0], rows[rows.len() - 1] + 1)
    };
    let marked = |at| marked_of(at, 7);
    assert_eq!(marked(0).0, 116);
    for at in 1..7 {
        assert_eq!(marked(at).0, marked(at - 1).1, "{at}");
    }
    assert_eq!(marked(6).1, 1084);
    // However many there are it can be seen, and stays on the bar.
    assert_eq!(marked_of(0, 900), (116, 140));
    assert_eq!(marked_of(899, 900), (1060, 1084));
}
