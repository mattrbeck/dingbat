//! Fixed-size memory regions.

use core::ops::{Deref, DerefMut};

/// `N` bytes on the heap, zeroed at birth. The size is part of the type, so
/// an index masked to `N - 1` needs no bounds check, which a `Vec` cannot
/// promise.
#[derive(Clone, PartialEq, Eq)]
pub struct Ram<const N: usize>(Box<[u8; N]>);

impl<const N: usize> Default for Ram<N> {
    fn default() -> Self {
        // Through a Vec: `Box::new([0; N])` would build the array on the stack first.
        Ram(vec![0u8; N].into_boxed_slice().try_into().unwrap())
    }
}

/// A zeroed region; `N` comes from the field it is assigned to.
pub fn ram<const N: usize>() -> Ram<N> {
    Ram::default()
}

impl<const N: usize> Deref for Ram<N> {
    type Target = [u8; N];
    #[inline(always)]
    fn deref(&self) -> &[u8; N] {
        &self.0
    }
}

impl<const N: usize> DerefMut for Ram<N> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [u8; N] {
        &mut self.0
    }
}
