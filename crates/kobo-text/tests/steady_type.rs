//! A program of its own, because a typeface is put in once for each.
#![cfg(debug_assertions)]

use kobo_ui::{has_typesetter, measure_text, FontSize, CLARA_BW_METRICS};
use std::thread;

fn width() -> i32 {
    measure_text("A line of a page", FontSize::Body).0
}

/// Another test starting an application must not change the letters this one
/// is halfway through measuring with.
#[test]
fn a_thread_goes_on_in_the_type_it_began_with_until_it_puts_the_typeface_in() {
    let began_with = width();
    assert!(!has_typesetter());
    let real = thread::spawn(|| {
        kobo_text::install(CLARA_BW_METRICS).expect("the bundled fonts");
        width()
    })
    .join()
    .unwrap();
    assert_ne!(real, began_with);
    assert_eq!(width(), began_with);
    assert!(!has_typesetter());
    assert_eq!(thread::spawn(width).join().unwrap(), real);
    kobo_text::install(CLARA_BW_METRICS).expect("the bundled fonts");
    assert_eq!(width(), real);
    assert!(has_typesetter());
}
