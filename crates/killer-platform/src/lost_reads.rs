//! Counts the reads that were given up although the file is there: the server refuses it for now, or the network is gone.
//! What was built meanwhile lacks something. Whoever builds compares the count before and after, and builds again later.
//! A file that is missing or broken for good doesn't count, because no other try would bring it.

use std::cell::Cell;

/// What a build that lacks something says of itself.
pub const REFUSED: &str = "the server refuses some of the game files for now";

thread_local! {
    static COUNT: Cell<u32> = const { Cell::new(0) };
}

pub fn note() {
    COUNT.set(COUNT.get().wrapping_add(1));
}

pub fn count() -> u32 {
    COUNT.get()
}
