//! Pieces on both sides of the size from which the system gives them itself.

use dlmalloc::{GlobalDlmalloc, LARGE};

#[global_allocator]
static MEMORY: GlobalDlmalloc = GlobalDlmalloc;

#[test]
fn what_is_in_a_piece_stays_when_it_grows_and_shrinks_past_the_limit() {
    let mut v: Vec<u8> = Vec::new();
    for size in [1, 1000, LARGE - 1, LARGE, LARGE * 9, LARGE + 1, LARGE - 1, 10] {
        v.resize(size, 7);
        v.shrink_to_fit();
        assert_eq!(v.capacity(), size);
        assert!(v.iter().all(|b| *b == 7));
    }
}

#[test]
fn pieces_of_every_size_are_apart_and_begin_empty() {
    let mut all: Vec<Vec<u8>> = Vec::new();
    for i in 0..4000_usize {
        let size = (i * 7919) % (LARGE * 2) + 1;
        let mut v = vec![0_u8; size];
        assert!(v.iter().all(|b| *b == 0));
        v.fill(i as u8);
        if i % 3 == 0 && !all.is_empty() {
            all.swap_remove(i % all.len());
        }
        all.push(v);
        if all.len() > 200 {
            all.remove(0);
        }
    }
    assert!(all.iter().all(|v| v.iter().all(|b| *b == v[0])));
}

#[test]
fn more_than_there_is_is_refused_and_ends_nothing() {
    let mut v: Vec<u8> = Vec::new();
    assert!(v.try_reserve_exact(isize::MAX as usize).is_err());
}
