//! What the standard library has of this from Rust 1.88 on, for the compiler of this project.

use bytemuck::Pod;

/// `as_chunks()` and `as_chunks_mut()` of slices: arrays of `N`, and what is left after the last.
pub(crate) trait InChunks<T: Pod> {
    fn in_chunks<const N: usize>(&self) -> (&[[T; N]], &[T]);
    fn in_chunks_mut<const N: usize>(&mut self) -> (&mut [[T; N]], &mut [T]);
}

impl<T: Pod> InChunks<T> for [T] {
    #[inline(always)]
    fn in_chunks<const N: usize>(&self) -> (&[[T; N]], &[T]) {
        let (whole, rest) = self.split_at(self.len() / N * N);
        (bytemuck::cast_slice(whole), rest)
    }

    #[inline(always)]
    fn in_chunks_mut<const N: usize>(&mut self) -> (&mut [[T; N]], &mut [T]) {
        let (whole, rest) = self.split_at_mut(self.len() / N * N);
        (bytemuck::cast_slice_mut(whole), rest)
    }
}

/// The first `count` of `list`, which keeps the others: none if it has not as many.
pub(crate) fn take_first<'a, T>(list: &mut &'a [T], count: usize) -> &'a [T] {
    let Some((first, rest)) = list.split_at_checked(count) else {
        return &[];
    };
    *list = rest;
    first
}
